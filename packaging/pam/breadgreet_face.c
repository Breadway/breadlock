#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <security/pam_appl.h>
#include <security/pam_ext.h>
#include <security/pam_modules.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "face_control.h"

#define METHOD_PROMPT "breadgreet:sign-in-method:v1"
#define FACE_SERVICE "breadgreet-face"
/* Arch keeps PAM policy here; the public headers don't export a macro. */
#define PAM_CONFDIR "/etc/pam.d"
/* Howdy waits at most a few seconds for a face; the rest is headroom for a
   slow camera open. A wedged driver read is killed at this bound. */
#define DEFAULT_SCAN_TIMEOUT_MS 8000

/* The matcher must never ask the greeter for credentials. */
static int face_conversation(int count, const struct pam_message **messages,
                             struct pam_response **response, void *data)
{
    (void)data;
    if (count <= 0)
        return PAM_CONV_ERR;
    for (int i = 0; i < count; i++) {
        int style = messages[i]->msg_style;
        /* A prompt means the stack fell through to something that wants a
           password. A face attempt must never feed that a credential. */
        if (style != PAM_TEXT_INFO && style != PAM_ERROR_MSG)
            return PAM_CONV_ERR;
    }
    *response = calloc((size_t)count, sizeof(**response));
    return *response == NULL ? PAM_BUF_ERR : PAM_SUCCESS;
}

/* Scan result reported by the child process. */
enum scan_result { SCAN_MATCHED = 0, SCAN_MISSED = 1, SCAN_INCOMPLETE = 2 };

/* Did the marker run? Aggregate success is not proof of a match: an
   incomplete policy can also succeed. */
static int face_marked(pam_handle_t *face)
{
    int marked = 0;
    char **env = pam_getenvlist(face);
    for (char **item = env; item != NULL && *item != NULL; item++) {
        if (strcmp(*item, BREADGREET_FACE_MATCHED_ENV "=1") == 0)
            marked = 1;
        free(*item);
    }
    free(env);
    return marked;
}

/* Child side: the nested matcher stack. Returns a scan_result. */
static int run_matcher(const char *username, const char *confdir)
{
    pam_handle_t *face = NULL;
    const struct pam_conv conv = {face_conversation, NULL};
    int result = pam_start_confdir(FACE_SERVICE, username, &conv, confdir, &face);
    if (result != PAM_SUCCESS)
        return SCAN_MISSED;
    result = pam_authenticate(face, PAM_SILENT);
    int matched = result == PAM_SUCCESS && face_marked(face);
    pam_end(face, result);
    if (matched)
        return SCAN_MATCHED;
    return result == PAM_CONV_ERR ? SCAN_INCOMPLETE : SCAN_MISSED;
}

static int64_t monotonic_ns(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
        return -1;
    return (int64_t)now.tv_sec * 1000000000 + now.tv_nsec;
}

/* Run the matcher in its own process group so a wedged camera read can be
   killed instead of holding greetd's PAM worker (and every later sign-in)
   forever. Returns SCAN_MISSED on any failure or timeout. */
static int bounded_matcher(const char *username, const char *confdir, int timeout_ms)
{
    int64_t start = monotonic_ns();
    int fds[2];
    if (start < 0 || pipe(fds) != 0)
        return SCAN_MISSED;
    pid_t pid = fork();
    if (pid < 0) {
        close(fds[0]);
        close(fds[1]);
        return SCAN_MISSED;
    }
    if (pid == 0) {
        close(fds[0]);
        /* Both sides set the group so there is no race with the parent. */
        setpgid(0, 0);
        unsigned char code = (unsigned char)run_matcher(username, confdir);
        ssize_t written = write(fds[1], &code, 1);
        (void)written;
        _exit(0);
    }
    close(fds[1]);
    setpgid(pid, pid);

    struct pollfd pfd = {.fd = fds[0], .events = POLLIN};
    int64_t deadline = start + (int64_t)timeout_ms * 1000000;
    int ready = 0;
    for (;;) {
        int64_t now = monotonic_ns();
        if (now < 0 || now >= deadline)
            break;
        /* Round up to poll's millisecond resolution. After a signal or a
           timeout, check the original deadline before waiting again. */
        int remaining_ms = (int)((deadline - now + 999999) / 1000000);
        ready = poll(&pfd, 1, remaining_ms);
        if (ready > 0 || (ready < 0 && errno != EINTR))
            break;
        ready = 0;
    }
    int code = SCAN_MISSED;
    if (ready > 0 && (pfd.revents & (POLLIN | POLLHUP))) {
        unsigned char byte = SCAN_MISSED;
        ssize_t received;
        do {
            received = read(fds[0], &byte, 1);
        } while (received < 0 && errno == EINTR);
        if (received == 1)
            code = byte;
    } else {
        /* The deadline expired or the wait failed. Also kills Howdy's
           Python compare process in the same group. */
        kill(-pid, SIGKILL);
    }
    close(fds[0]);
    int status;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {
    }
    return code;
}

/* `scan_timeout_ms=` and `confdir=` are root-controlled module arguments;
   confdir exists so the fixture tests can run without touching /etc/pam.d. */
static void parse_args(int argc, const char **argv, int *timeout_ms, const char **confdir)
{
    *timeout_ms = DEFAULT_SCAN_TIMEOUT_MS;
    *confdir = PAM_CONFDIR;
    for (int i = 0; i < argc; i++) {
        const char *arg = argv[i];
        if (strncmp(arg, "scan_timeout_ms=", 16) == 0) {
            long value = strtol(arg + 16, NULL, 10);
            if (value >= 100 && value <= 60000)
                *timeout_ms = (int)value;
        } else if (strncmp(arg, "confdir=", 8) == 0 && arg[8] == '/') {
            *confdir = arg + 8;
        }
    }
}

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)flags;
    int timeout_ms;
    const char *confdir;
    parse_args(argc, argv, &timeout_ms, &confdir);

    const char *service = NULL;
    const char *username = NULL;
    if (pam_get_item(pamh, PAM_SERVICE, (const void **)&service) != PAM_SUCCESS ||
        service == NULL || strcmp(service, "greetd") != 0 ||
        pam_get_user(pamh, &username, NULL) != PAM_SUCCESS ||
        username == NULL || username[0] == '\0')
        return PAM_IGNORE;

    char *method = NULL;
    int result = pam_prompt(pamh, PAM_PROMPT_ECHO_ON, &method, "%s", METHOD_PROMPT);
    int scan = result == PAM_SUCCESS && method != NULL && strcmp(method, "face") == 0;
    free(method);
    if (result == PAM_CONV_ERR)
        return PAM_ABORT;
    if (!scan)
        return PAM_IGNORE;

    char policy[PATH_MAX];
    if (snprintf(policy, sizeof(policy), "%s/%s", confdir, FACE_SERVICE) >= (int)sizeof(policy) ||
        access(policy, R_OK) != 0)
        return PAM_IGNORE;

    int notified = pam_info(pamh, "Looking for your face…");
    if (notified != PAM_SUCCESS)
        return notified == PAM_CONV_ERR ? PAM_ABORT : PAM_IGNORE;

    int code = bounded_matcher(username, confdir, timeout_ms);
    if (code == SCAN_MATCHED)
        return PAM_SUCCESS;

    /* A cancelled outer conversation (Escape) must stop the stack: letting it
       continue to pam_unix would make system-auth's pam_faillock authfail
       record a failure even though no password was ever entered. The policy
       maps abort=die; a miss maps to ignore so the password prompt stays. */
    notified = pam_info(
        pamh,
        code == SCAN_INCOMPLETE
            ? "Face sign-in did not complete. Enter your password."
            : "Face unlock unavailable or no match. Enter your password.");
    if (notified == PAM_CONV_ERR)
        return PAM_ABORT;
    return PAM_IGNORE;
}

int pam_sm_setcred(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)pamh;
    (void)flags;
    (void)argc;
    (void)argv;
    return PAM_IGNORE;
}

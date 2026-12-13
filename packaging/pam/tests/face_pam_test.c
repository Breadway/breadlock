/* Fixture regressions for pam_breadgreet_face.so and pam_breadgreet_marker.so.
 *
 * Runs as the invoking user. pam_start_confdir reads policies from a temporary
 * directory, so nothing under /etc is touched and no root is needed. The face
 * matcher is replaced by pam_debug or the slow fixture module.
 *
 * Usage: face_pam_test <pam_breadgreet_face.so> <pam_breadgreet_marker.so> <slow_matcher.so> <policy-dir>
 */
#include <errno.h>
#include <pwd.h>
#include <security/pam_appl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static char fixture_dir[256];
static const char *face_so;
static const char *marker_so;
static const char *slow_so;
static const char *policy_dir;
static const char *username;
static int failures;
static volatile sig_atomic_t scan_interrupted;

enum cancel_at { NEVER, METHOD, SCAN, MISS };

struct conv_state {
    const char *method;
    const char *password;
    enum cancel_at cancel;
    int password_prompts;
    int authsucc;
    int scan_announced;
};

static void notice_interrupt(int signal)
{
    (void)signal;
    scan_interrupted = 1;
}

static int converse(int count, const struct pam_message **messages,
                    struct pam_response **response, void *data)
{
    struct conv_state *state = data;
    if (count <= 0)
        return PAM_CONV_ERR;
    for (int i = 0; i < count; i++) {
        const char *text = messages[i]->msg;
        if ((state->cancel == METHOD && strcmp(text, "breadgreet:sign-in-method:v1") == 0) ||
            (state->cancel == SCAN && scan_interrupted) ||
            (state->cancel == MISS && strstr(text, "Enter your password.") != NULL))
            return PAM_CONV_ERR;
        if (strstr(text, "Looking for your face") != NULL)
            state->scan_announced++;
        if (strcmp(text, "fixture:authsucc") == 0)
            state->authsucc++;
    }
    struct pam_response *answers = calloc((size_t)count, sizeof(*answers));
    if (answers == NULL)
        return PAM_BUF_ERR;
    for (int i = 0; i < count; i++) {
        const char *text = messages[i]->msg;
        switch (messages[i]->msg_style) {
        case PAM_PROMPT_ECHO_ON:
            answers[i].resp = strdup(strcmp(text, "breadgreet:sign-in-method:v1") == 0
                                         ? state->method
                                         : "");
            break;
        case PAM_PROMPT_ECHO_OFF:
            state->password_prompts++;
            answers[i].resp = strdup(state->password);
            break;
        default:
            break;
        }
    }
    *response = answers;
    return PAM_SUCCESS;
}

static int authenticate(struct conv_state *state)
{
    pam_handle_t *handle = NULL;
    struct pam_conv conv = {converse, state};
    if (pam_start_confdir("greetd", username, &conv, fixture_dir, &handle) != PAM_SUCCESS)
        return -1;
    int result = pam_authenticate(handle, 0);
    pam_end(handle, result);
    return result;
}

static FILE *open_file(const char *dir, const char *name, const char *mode)
{
    char path[512];
    snprintf(path, sizeof(path), "%s/%s", dir, name);
    FILE *file = fopen(path, mode);
    if (file == NULL) {
        perror(path);
        exit(2);
    }
    return file;
}

static void write_policy(const char *name, const char *format, ...)
{
    FILE *file = open_file(fixture_dir, name, "w");
    va_list args;
    va_start(args, format);
    vfprintf(file, format, args);
    va_end(args);
    fclose(file);
}

/* Retain the example's controls and line positions. Stub only the host
   guards and authsucc. The unprivileged build user cannot verify real tally
   resets for arbitrary users, and the fixture must not touch host tallies. */
static void write_outer(const char *extra_args, int deny_after_authsucc)
{
    FILE *source = open_file(policy_dir, "greetd-face.example", "r");
    FILE *policy = open_file(fixture_dir, "greetd", "w");
    char *line = NULL;
    size_t size = 0;
    while (getline(&line, &size, source) >= 0) {
        char *module;
        if (line[0] == '#') {
            fputs(line, policy);
        } else if ((module = strstr(line, "pam_breadgreet_face.so")) != NULL) {
            fprintf(policy, "%.*s%s confdir=%s%s\n", (int)(module - line), line,
                    face_so, fixture_dir, extra_args);
        } else if ((module = strstr(line, "pam_faillock.so authsucc")) != NULL) {
            fprintf(policy, "%.*spam_echo.so fixture:authsucc\n", (int)(module - line), line);
        } else if ((module = strstr(line, "pam_env.so")) != NULL) {
            fprintf(policy, "%.*spam_env.so conffile=/dev/null envfile=/dev/null\n",
                    (int)(module - line), line);
        } else if ((module = strstr(line, "pam_securetty.so")) != NULL ||
                   (module = strstr(line, "pam_nologin.so")) != NULL ||
                   (module = strstr(line, "pam_shells.so")) != NULL) {
            fprintf(policy, "%.*spam_permit.so\n", (int)(module - line), line);
        } else {
            fputs(line, policy);
        }
    }
    if (deny_after_authsucc)
        fputs("auth required pam_deny.so\n", policy);
    free(line);
    fclose(source);
    fclose(policy);
    /* Request a password through PAM without consulting the host's shadow DB. */
    write_policy("system-local-login", "auth required pam_exec.so expose_authtok /usr/bin/false\n");
}

static void write_nested(const char *matcher)
{
    FILE *source = open_file(policy_dir, "breadgreet-face", "r");
    FILE *policy = open_file(fixture_dir, "breadgreet-face", "w");
    char *line = NULL;
    size_t size = 0;
    while (getline(&line, &size, source) >= 0) {
        char *module;
        if (line[0] != '#' && (module = strstr(line, "pam_howdy.so")) != NULL)
            fprintf(policy, "%.*s%s\n", (int)(module - line), line, matcher);
        else if (line[0] != '#' && (module = strstr(line, "pam_breadgreet_marker.so")) != NULL)
            fprintf(policy, "%.*s%s\n", (int)(module - line), line, marker_so);
        else if (line[0] != '#' && strstr(line, "pam_faillock.so") != NULL)
            fprintf(policy, "%.*s dir=%s\n", (int)strcspn(line, "\n"), line, fixture_dir);
        else
            fputs(line, policy);
    }
    free(line);
    fclose(source);
    fclose(policy);
}

static void check(const char *label, int passed)
{
    printf("%s %s\n", passed ? "PASS" : "FAIL", label);
    failures += !passed;
}

static long elapsed_ms(struct timespec start)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
}

int main(int argc, char **argv)
{
    if (argc != 5) {
        fprintf(stderr,
                "usage: %s <pam_breadgreet_face.so> <pam_breadgreet_marker.so> <slow_matcher.so> <policy-dir>\n",
                argv[0]);
        return 2;
    }
    face_so = realpath(argv[1], NULL);
    marker_so = realpath(argv[2], NULL);
    slow_so = realpath(argv[3], NULL);
    policy_dir = argv[4];
    username = getpwuid(getuid())->pw_name;
    if (face_so == NULL || marker_so == NULL || slow_so == NULL) {
        perror("realpath");
        return 2;
    }
    snprintf(fixture_dir, sizeof(fixture_dir), "/tmp/face-pam-test-XXXXXX");
    if (mkdtemp(fixture_dir) == NULL) {
        perror("mkdtemp");
        return 2;
    }

    const struct conv_state face_attempt = {.method = "face", .password = "wrong-password"};
    struct conv_state state = face_attempt;

    /* Positive control: a matcher success plus the marker authenticates. */
    write_outer("", 0);
    write_nested("pam_debug.so auth=success");
    int result = authenticate(&state);
    check("a match authenticates through authsucc without asking for a password",
          result == PAM_SUCCESS && state.authsucc == 1 && state.password_prompts == 0);

    state = face_attempt;
    write_outer("", 1);
    result = authenticate(&state);
    check("a match still obeys required auth controls after authsucc",
          result == PAM_AUTH_ERR && state.authsucc == 1 && state.password_prompts == 0);
    write_outer("", 0);

    state = face_attempt;
    state.method = "password";
    write_policy("system-local-login", "auth required pam_exec.so expose_authtok /usr/bin/true\n");
    result = authenticate(&state);
    check("password success skips the face-only authsucc",
          result == PAM_SUCCESS && state.password_prompts == 1 && state.authsucc == 0 &&
              state.scan_announced == 0);
    write_outer("", 0);

    /* Aggregate success alone must not be accepted. */
    write_policy("breadgreet-face", "auth required pam_debug.so auth=success\n");
    state = face_attempt;
    result = authenticate(&state);
    check("aggregate success without the marker is rejected", result != 0 && state.authsucc == 0);

    write_policy("bad-marker", "BREADGREET_FACE_MATCHED=0\n");
    write_policy("breadgreet-face",
                 "auth required pam_env.so conffile=/dev/null envfile=%s/bad-marker\n",
                 fixture_dir);
    state = face_attempt;
    result = authenticate(&state);
    check("aggregate success with a zero marker is rejected", result != 0 && state.authsucc == 0);

    /* A miss falls through to the password prompt. */
    state = face_attempt;
    write_nested("pam_debug.so auth=ignore");
    result = authenticate(&state);
    check("a miss falls through to the password prompt",
          result != 0 && state.password_prompts > 0 && state.authsucc == 0);

    state = face_attempt;
    state.cancel = MISS;
    result = authenticate(&state);
    check("cancelling the fallback message returns PAM_ABORT without a password prompt",
          result == PAM_ABORT && state.scan_announced == 1 && state.password_prompts == 0);

    /* A cancelled conversation stops the stack before password handling. */
    state = face_attempt;
    state.cancel = METHOD;
    write_nested("pam_debug.so auth=success");
    result = authenticate(&state);
    check("a cancelled conversation returns PAM_ABORT",
          result == PAM_ABORT && state.password_prompts == 0);

    struct sigaction action = {.sa_handler = notice_interrupt};
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGUSR1, &action, NULL) != 0) {
        perror("sigaction");
        return 2;
    }
    char matcher[1024];
    snprintf(matcher, sizeof(matcher), "%s %s/cancel-matcher-pid miss", slow_so, fixture_dir);
    write_nested(matcher);
    state = face_attempt;
    state.cancel = SCAN;
    result = authenticate(&state);
    check("cancel during scan is observed at the next PAM message",
          result == PAM_ABORT && scan_interrupted && state.scan_announced == 1 &&
              state.password_prompts == 0);

    /* A signal during poll must neither end the scan early nor bypass the
       kill. Finish the outer stack immediately after the matcher returns. */
    write_outer(" scan_timeout_ms=500", 0);
    snprintf(matcher, sizeof(matcher), "%s %s/matcher-pid", slow_so, fixture_dir);
    write_nested(matcher);
    state = face_attempt;
    state.cancel = SCAN;
    scan_interrupted = 0;
    struct timespec start;
    clock_gettime(CLOCK_MONOTONIC, &start);
    result = authenticate(&state);
    long took = elapsed_ms(start);
    check("an interrupted poll still honors scan_timeout_ms",
          result == PAM_ABORT && scan_interrupted && took >= 490 && took < 2000);
    FILE *pid_file = open_file(fixture_dir, "matcher-pid", "r");
    int pid;
    check("the timed-out matcher process was killed and reaped",
          fscanf(pid_file, "%d", &pid) == 1 && pid > 1 && kill(pid, 0) == -1 && errno == ESRCH);
    fclose(pid_file);

    char cleanup[512];
    snprintf(cleanup, sizeof(cleanup), "rm -rf '%s'", fixture_dir);
    if (system(cleanup) != 0)
        fprintf(stderr, "could not remove %s\n", fixture_dir);
    printf("%s\n", failures == 0 ? "all face PAM regressions passed" : "face PAM regressions FAILED");
    return failures == 0 ? 0 : 1;
}

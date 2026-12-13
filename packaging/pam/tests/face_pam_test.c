/* Fixture regressions for pam_breadgreet_face.so and pam_breadgreet_marker.so.
 *
 * Runs as the invoking user. pam_start_confdir reads policies from a temporary
 * directory, so nothing under /etc is touched and no root is needed. The face
 * matcher is replaced by pam_debug (or a slow pam_exec for the timeout test).
 *
 * Usage: face_pam_test <pam_breadgreet_face.so> <pam_breadgreet_marker.so> <slow_matcher.so>
 */
#include <errno.h>
#include <pwd.h>
#include <security/pam_appl.h>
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
static const char *username;
static int failures;

struct conv_state {
    const char *method;
    const char *password;
    int cancel;
    int password_prompts;
};

static int converse(int count, const struct pam_message **messages,
                    struct pam_response **response, void *data)
{
    struct conv_state *state = data;
    if (count <= 0 || state->cancel)
        return PAM_CONV_ERR;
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

static void write_policy(const char *name, const char *format, ...)
{
    char path[512];
    snprintf(path, sizeof(path), "%s/%s", fixture_dir, name);
    FILE *file = fopen(path, "w");
    if (file == NULL) {
        perror(path);
        exit(2);
    }
    va_list args;
    va_start(args, format);
    vfprintf(file, format, args);
    va_end(args);
    fclose(file);
}

/* Outer stack: selection, then the password path, so a miss is observable. */
static void write_outer(const char *extra_args)
{
    write_policy("greetd",
                 "auth [success=done abort=die default=ignore] %s confdir=%s%s\n"
                 "auth required pam_unix.so\n"
                 "account required pam_permit.so\n",
                 face_so, fixture_dir, extra_args);
}

static void write_nested(const char *matcher)
{
    write_policy("breadgreet-face",
                 "auth requisite pam_localuser.so\n"
                 "auth requisite pam_faillock.so preauth silent\n"
                 "auth [success=1 default=ignore] %s\n"
                 "auth requisite pam_deny.so\n"
                 "auth required %s\n",
                 matcher, marker_so);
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
    if (argc != 4) {
        fprintf(stderr,
                "usage: %s <pam_breadgreet_face.so> <pam_breadgreet_marker.so> <slow_matcher.so>\n",
                argv[0]);
        return 2;
    }
    face_so = realpath(argv[1], NULL);
    marker_so = realpath(argv[2], NULL);
    slow_so = realpath(argv[3], NULL);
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

    struct conv_state state = {"face", "wrong-password", 0, 0};

    /* Positive control: a matcher success plus the marker authenticates. */
    write_outer("");
    write_nested("pam_debug.so auth=success");
    check("matcher success with the marker authenticates", authenticate(&state) == 0);

    /* Aggregate success alone must not be accepted. */
    write_policy("breadgreet-face", "auth required pam_debug.so auth=success\n");
    int result = authenticate(&state);
    check("aggregate success without the marker is rejected", result != 0);

    /* A miss falls through to the password prompt. */
    state.password_prompts = 0;
    write_nested("pam_debug.so auth=ignore");
    result = authenticate(&state);
    check("a miss falls through to the password prompt",
          result != 0 && state.password_prompts > 0);

    /* A cancelled conversation stops the stack instead of reaching pam_unix. */
    state = (struct conv_state){"face", "wrong-password", 1, 0};
    write_nested("pam_debug.so auth=success");
    result = authenticate(&state);
    check("a cancelled conversation returns PAM_ABORT",
          result == PAM_ABORT && state.password_prompts == 0);

    /* A wedged matcher is killed at the bound instead of holding the caller.
       A fast outer stack keeps the measurement about the wrapper itself. */
    write_policy("greetd",
                 "auth [success=done abort=die default=ignore] %s confdir=%s scan_timeout_ms=300\n"
                 "auth required pam_debug.so auth=auth_err\n"
                 "account required pam_permit.so\n",
                 face_so, fixture_dir);
    write_nested(slow_so);
    struct timespec start;
    clock_gettime(CLOCK_MONOTONIC, &start);
    state = (struct conv_state){"face", "wrong-password", 0, 0};
    result = authenticate(&state);
    long took = elapsed_ms(start);
    check("a wedged matcher is bounded by scan_timeout_ms", result != 0 && took < 2000);

    char cleanup[512];
    snprintf(cleanup, sizeof(cleanup), "rm -rf '%s'", fixture_dir);
    if (system(cleanup) != 0)
        fprintf(stderr, "could not remove %s\n", fixture_dir);
    printf("%s\n", failures == 0 ? "all face PAM regressions passed" : "face PAM regressions FAILED");
    return failures == 0 ? 0 : 1;
}

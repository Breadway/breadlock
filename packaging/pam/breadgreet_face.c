#include <security/pam_appl.h>
#include <security/pam_ext.h>
#include <security/pam_modules.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "face_control.h"

#define METHOD_PROMPT "breadgreet:sign-in-method:v1"
#define FACE_SERVICE "breadgreet-face"
/* Arch keeps PAM policy here; the public headers don't export a macro. */
#define PAM_CONFDIR "/etc/pam.d"
/* Nested policy: guards, then the matcher, then a stack failure so an
   incomplete policy cannot succeed, then the marker proving a match. */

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

/* The marker records a positive match on the nested handle. The aggregate
   PAM result alone is not proof: an incomplete policy can also succeed. */
static int face_matched(pam_handle_t *face)
{
    const void *matched = NULL;
    return pam_get_data(face, FACE_MATCHED_DATA, &matched) == PAM_SUCCESS && matched != NULL;
}

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)flags;
    (void)argc;
    (void)argv;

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

    /* Do not fall back to PAM's 'other' service when the matcher is missing. */
    if (access(PAM_CONFDIR "/" FACE_SERVICE, R_OK) != 0)
        return PAM_IGNORE;
    pam_handle_t *face = NULL;
    const struct pam_conv conv = {face_conversation, NULL};
    if (pam_start(FACE_SERVICE, username, &conv, &face) != PAM_SUCCESS)
        return PAM_IGNORE;

    int notified = pam_info(pamh, "Looking for your face…");
    if (notified != PAM_SUCCESS) {
        pam_end(face, PAM_ABORT);
        return notified == PAM_CONV_ERR ? PAM_ABORT : PAM_IGNORE;
    }

    result = pam_authenticate(face, PAM_SILENT);
    int matched = result == PAM_SUCCESS && face_matched(face);
    pam_end(face, result);

    if (matched)
        return PAM_SUCCESS;

    /* A cancelled outer conversation (Escape) must stop the stack: letting it
       continue to pam_unix would make system-auth's pam_faillock authfail
       record a failure even though no password was ever entered. The policy
       maps abort=die; a miss maps to ignore so the password prompt stays. */
    notified = pam_info(
        pamh,
        result == PAM_CONV_ERR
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

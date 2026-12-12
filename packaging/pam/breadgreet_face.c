#include <security/pam_appl.h>
#include <security/pam_ext.h>
#include <security/pam_modules.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define METHOD_PROMPT "breadgreet:sign-in-method:v1"

/* The matcher must never ask the greeter for credentials. */
static int face_conversation(int count, const struct pam_message **messages,
                             struct pam_response **response, void *data)
{
    (void)data;
    if (count <= 0)
        return PAM_CONV_ERR;
    for (int i = 0; i < count; i++) {
        int style = messages[i]->msg_style;
        if (style != PAM_TEXT_INFO && style != PAM_ERROR_MSG)
            return PAM_CONV_ERR;
    }
    *response = calloc((size_t)count, sizeof(**response));
    return *response == NULL ? PAM_BUF_ERR : PAM_SUCCESS;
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
    if (!scan)
        return PAM_IGNORE;

    if (pam_info(pamh, "Looking for your face…") != PAM_SUCCESS)
        return PAM_IGNORE;

    /* Do not fall back to PAM's 'other' service if the matcher is missing. */
    pam_handle_t *face = NULL;
    const struct pam_conv conv = {face_conversation, NULL};
    result = PAM_SERVICE_ERR;
    if (access("/etc/pam.d/breadgreet-face", R_OK) == 0)
        result = pam_start("breadgreet-face", username, &conv, &face);
    if (result == PAM_SUCCESS) {
        result = pam_authenticate(face, PAM_SILENT);
        pam_end(face, result);
    }
    if (result == PAM_SUCCESS)
        return PAM_SUCCESS;

    pam_info(pamh, "Face unlock unavailable or no match. Enter your password.");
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

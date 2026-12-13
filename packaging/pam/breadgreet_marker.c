/* Runs after a successful face match in the nested breadgreet-face stack and
   records it for pam_breadgreet_face, which never trusts aggregate PAM success
   by itself. It grants nothing on its own. pam_get_data is module-only in
   recent Linux-PAM, so the marker travels in the PAM environment, which is
   readable by the calling application. */
#include <security/pam_modules.h>
#include <stddef.h>

#include "face_control.h"

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)flags;
    (void)argc;
    (void)argv;
    return pam_putenv(pamh, BREADGREET_FACE_MATCHED_ENV "=1");
}

int pam_sm_setcred(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)pamh;
    (void)flags;
    (void)argc;
    (void)argv;
    return PAM_IGNORE;
}

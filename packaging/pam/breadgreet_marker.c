/* Runs after a successful face match in the nested breadgreet-face stack and
   records it for pam_breadgreet_face, which never trusts aggregate PAM success
   by itself. A no-op marker: it grants nothing on its own. */
#include <security/pam_modules.h>
#include <stddef.h>

#include "face_control.h"

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)flags;
    (void)argc;
    (void)argv;
    return pam_set_data(pamh, FACE_MATCHED_DATA, (void *)1, NULL);
}

int pam_sm_setcred(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)pamh;
    (void)flags;
    (void)argc;
    (void)argv;
    return PAM_IGNORE;
}

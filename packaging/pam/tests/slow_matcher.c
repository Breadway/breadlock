/* A deliberately wedged PAM matcher for the face sign-in timeout regression:
   it never returns, so only pam_breadgreet_face's process bound can end it. */
#include <security/pam_modules.h>
#include <unistd.h>

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)pamh;
    (void)flags;
    (void)argc;
    (void)argv;
    for (;;)
        pause();
}

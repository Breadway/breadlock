/* A deliberately wedged PAM matcher for the face sign-in timeout regression:
   it waits longer than the test's bound, with an alarm as a fixture failsafe. */
#include <security/pam_modules.h>
#include <signal.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>

int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv)
{
    (void)pamh;
    (void)flags;
    if (argc < 1)
        return PAM_SERVICE_ERR;
    FILE *pid_file = fopen(argv[0], "w");
    if (pid_file == NULL)
        return PAM_SERVICE_ERR;
    fprintf(pid_file, "%ld\n", (long)getpid());
    fclose(pid_file);
    /* Give the wrapper time to enter poll before interrupting it. */
    struct timespec delay = {.tv_nsec = 100000000};
    nanosleep(&delay, NULL);
    kill(getppid(), SIGUSR1);
    if (argc > 1)
        return PAM_AUTH_ERR;
    alarm(3);
    for (;;)
        pause();
}

#ifndef BREADGREET_FACE_CONTROL_H
#define BREADGREET_FACE_CONTROL_H

/* Exported by the marker in the nested breadgreet-face stack, after the face
   matcher succeeded. pam_breadgreet_face requires it because the aggregate
   PAM result alone can also be success for an incomplete policy. */
#define BREADGREET_FACE_MATCHED_ENV "BREADGREET_FACE_MATCHED"

#endif

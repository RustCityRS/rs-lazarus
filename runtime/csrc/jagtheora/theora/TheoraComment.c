/* jagtheora.theora.TheoraComment: a th_comment, the comment header SetupInfo.decodeHeader reads into. */

#include <stdlib.h>

#include "jagtheora.h"

JNIEXPORT void JNICALL Java_jagtheora_theora_TheoraComment_init(JNIEnv *env, jobject self) {
    th_comment *tc = (th_comment *) malloc(sizeof(th_comment));
    if (tc != NULL) {
        th_comment_init(tc);
        jt_set_peer(env, self, tc);
    }
}

JNIEXPORT void JNICALL Java_jagtheora_theora_TheoraComment_clear(JNIEnv *env, jobject self) {
    th_comment *tc = (th_comment *) jt_peer(env, self);
    if (tc != NULL) {
        th_comment_clear(tc);
    }
    jt_drop_peer(env, self);
}

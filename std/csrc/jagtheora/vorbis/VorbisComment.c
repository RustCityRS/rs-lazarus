/* jagtheora.vorbis.VorbisComment: a vorbis_comment, the comment header VorbisInfo.headerIn reads into. */

#include <stdlib.h>

#include "jagtheora.h"

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisComment_init(JNIEnv *env, jobject self) {
    vorbis_comment *vc = (vorbis_comment *) malloc(sizeof(vorbis_comment));
    if (vc != NULL) {
        vorbis_comment_init(vc);
        jt_set_peer(env, self, vc);
    }
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisComment_clear(JNIEnv *env, jobject self) {
    vorbis_comment *vc = (vorbis_comment *) jt_peer(env, self);
    if (vc != NULL) {
        vorbis_comment_clear(vc);
    }
    jt_drop_peer(env, self);
}

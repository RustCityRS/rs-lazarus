/* jagtheora.vorbis.VorbisBlock: a vorbis_block, one audio packet's worth of synthesis. */

#include <stdlib.h>

#include "jagtheora.h"

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisBlock_init(JNIEnv *env, jobject self, jobject dspState) {
    vorbis_dsp_state *vd = (vorbis_dsp_state *) jt_peer(env, dspState);
    if (vd == NULL) {
        return;
    }
    vorbis_block *vb = (vorbis_block *) calloc(1, sizeof(vorbis_block));
    if (vb == NULL) {
        return;
    }
    if (vorbis_block_init(vd, vb) != 0) {
        free(vb);
        return;
    }
    jt_set_peer(env, self, vb);
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisBlock_clear(JNIEnv *env, jobject self) {
    vorbis_block *vb = (vorbis_block *) jt_peer(env, self);
    if (vb != NULL) {
        vorbis_block_clear(vb);
    }
    jt_drop_peer(env, self);
}

/* Decodes an audio packet into the block: 0, or < 0 for a packet that is not audio or is bad. */
JNIEXPORT jint JNICALL Java_jagtheora_vorbis_VorbisBlock_synthesis(JNIEnv *env, jobject self, jobject packet) {
    vorbis_block *vb = (vorbis_block *) jt_peer(env, self);
    ogg_packet *op = (ogg_packet *) jt_peer(env, packet);
    if (vb == NULL || op == NULL) {
        return OV_EFAULT;
    }
    return vorbis_synthesis(vb, op);
}

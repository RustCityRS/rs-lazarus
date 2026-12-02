/* jagtheora.vorbis.DSPState: a vorbis_dsp_state, which turns synthesized blocks into PCM. */

#include <stdlib.h>

#include "jagtheora.h"

static vorbis_dsp_state *dsp(JNIEnv *env, jobject self) {
    return (vorbis_dsp_state *) jt_peer(env, self);
}

/* Leaves the object without state (which the client takes as an error) when `info` does not hold
 * a stream's complete headers. */
JNIEXPORT void JNICALL Java_jagtheora_vorbis_DSPState_init(JNIEnv *env, jobject self, jobject info) {
    vorbis_info *vi = (vorbis_info *) jt_peer(env, info);
    if (vi == NULL) {
        return;
    }
    vorbis_dsp_state *vd = (vorbis_dsp_state *) calloc(1, sizeof(vorbis_dsp_state));
    if (vd == NULL) {
        return;
    }
    if (vorbis_synthesis_init(vd, vi) != 0) {
        free(vd);
        return;
    }
    jt_set_peer(env, self, vd);
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_DSPState_clear(JNIEnv *env, jobject self) {
    vorbis_dsp_state *vd = dsp(env, self);
    if (vd != NULL) {
        vorbis_dsp_clear(vd);
    }
    jt_drop_peer(env, self);
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_DSPState_blockIn(JNIEnv *env, jobject self, jobject block) {
    vorbis_dsp_state *vd = dsp(env, self);
    vorbis_block *vb = (vorbis_block *) jt_peer(env, block);
    if (vd != NULL && vb != NULL) {
        vorbis_synthesis_blockin(vd, vb);
    }
}

/* The PCM ready so far, as float[channels][samples] (samples may be 0). It stays ready until read. */
JNIEXPORT jobjectArray JNICALL Java_jagtheora_vorbis_DSPState_pcmOut(JNIEnv *env, jobject self, jint channels) {
    vorbis_dsp_state *vd = dsp(env, self);
    if (vd == NULL || channels < 0) {
        return NULL;
    }
    float **pcm = NULL;
    int samples = vorbis_synthesis_pcmout(vd, &pcm);
    if (samples < 0) {
        samples = 0;
    }
    jclass floatArray = (*env)->FindClass(env, "[F");
    jobjectArray out = (*env)->NewObjectArray(env, channels, floatArray, NULL);
    (*env)->DeleteLocalRef(env, floatArray);
    if (out == NULL) {
        return NULL;
    }
    const int available = vd->vi == NULL ? 0 : vd->vi->channels;
    for (jint c = 0; c < channels; c++) {
        jfloatArray channel = (*env)->NewFloatArray(env, samples);
        if (channel == NULL) {
            return NULL;
        }
        if (samples > 0 && pcm != NULL && c < available) {
            (*env)->SetFloatArrayRegion(env, channel, 0, samples, pcm[c]);
        }
        (*env)->SetObjectArrayElement(env, out, c, channel);
        (*env)->DeleteLocalRef(env, channel);
    }
    return out;
}

/* Marks `samples` of the ready PCM as consumed. */
JNIEXPORT void JNICALL Java_jagtheora_vorbis_DSPState_read(JNIEnv *env, jobject self, jint samples) {
    vorbis_dsp_state *vd = dsp(env, self);
    if (vd != NULL) {
        vorbis_synthesis_read(vd, samples);
    }
}

/* The time in seconds of the last granule position, or -1 when none is known yet. */
JNIEXPORT jdouble JNICALL Java_jagtheora_vorbis_DSPState_granuleTime(JNIEnv *env, jobject self) {
    vorbis_dsp_state *vd = dsp(env, self);
    return vd == NULL ? -1 : vorbis_granule_time(vd, vd->granulepos);
}

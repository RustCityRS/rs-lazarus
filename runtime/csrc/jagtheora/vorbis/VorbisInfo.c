/* jagtheora.vorbis.VorbisInfo: a vorbis_info, filled in by headerIn, and mirrored into the
 * object's `rate` and `channels` each time a header is read. */

#include <stdlib.h>

#include "jagtheora.h"

static jfieldID rateField;
static jfieldID channelsField;

static void lookUp(JNIEnv *env, jclass cls) {
    jt_class_field(env, cls, &rateField, "rate", "I");
    jt_class_field(env, cls, &channelsField, "channels", "I");
}

void jt_vorbis_info_publish(JNIEnv *env, jobject info, const vorbis_info *vi) {
    if (info == NULL || vi == NULL) {
        return;
    }
    jclass cls = (*env)->GetObjectClass(env, info);
    lookUp(env, cls);
    (*env)->DeleteLocalRef(env, cls);
    if (rateField != NULL) {
        (*env)->SetIntField(env, info, rateField, (jint) vi->rate);
    }
    if (channelsField != NULL) {
        (*env)->SetIntField(env, info, channelsField, (jint) vi->channels);
    }
}

/* Static: looks `rate` and `channels` up once. */
JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisInfo_initFields(JNIEnv *env, jclass cls) {
    lookUp(env, cls);
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisInfo_init(JNIEnv *env, jobject self) {
    vorbis_info *vi = (vorbis_info *) malloc(sizeof(vorbis_info));
    if (vi != NULL) {
        vorbis_info_init(vi);
        jt_set_peer(env, self, vi);
        jt_vorbis_info_publish(env, self, vi);
    }
}

JNIEXPORT void JNICALL Java_jagtheora_vorbis_VorbisInfo_clear(JNIEnv *env, jobject self) {
    vorbis_info *vi = (vorbis_info *) jt_peer(env, self);
    if (vi != NULL) {
        vorbis_info_clear(vi);
    }
    jt_drop_peer(env, self);
}

/* One of a stream's three headers: 0 when read, < 0 for an error. */
JNIEXPORT jint JNICALL Java_jagtheora_vorbis_VorbisInfo_headerIn(JNIEnv *env, jobject self, jobject comment, jobject packet) {
    vorbis_info *vi = (vorbis_info *) jt_peer(env, self);
    vorbis_comment *vc = (vorbis_comment *) jt_peer(env, comment);
    ogg_packet *op = (ogg_packet *) jt_peer(env, packet);
    if (vi == NULL || vc == NULL || op == NULL) {
        return OV_EFAULT;
    }
    int result = vorbis_synthesis_headerin(vi, vc, op);
    jt_vorbis_info_publish(env, self, vi);
    return result;
}

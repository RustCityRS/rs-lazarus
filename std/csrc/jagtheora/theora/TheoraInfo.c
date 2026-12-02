/* jagtheora.theora.TheoraInfo: a th_info, filled in by SetupInfo.decodeHeader, and mirrored into
 * the object's Java fields each time a header is read. */

#include <stdlib.h>

#include "jagtheora.h"

static struct {
    jfieldID versionMajor, versionMinor, versionSubMinor;
    jfieldID frameWidth, frameHeight, picWidth, picHeight, picX, picY;
    jfieldID fpsNumerator, fpsDenominator, aspectNumerator, aspectDenominator;
    jfieldID colourSpace, pixelFormat;
} fields;

static void lookUp(JNIEnv *env, jclass cls) {
    jt_class_field(env, cls, &fields.versionMajor, "versionMajor", "B");
    jt_class_field(env, cls, &fields.versionMinor, "versionMinor", "B");
    jt_class_field(env, cls, &fields.versionSubMinor, "versionSubMinor", "B");
    jt_class_field(env, cls, &fields.frameWidth, "frameWidth", "I");
    jt_class_field(env, cls, &fields.frameHeight, "frameHeight", "I");
    jt_class_field(env, cls, &fields.picWidth, "picWidth", "I");
    jt_class_field(env, cls, &fields.picHeight, "picHeight", "I");
    jt_class_field(env, cls, &fields.picX, "picX", "I");
    jt_class_field(env, cls, &fields.picY, "picY", "I");
    jt_class_field(env, cls, &fields.fpsNumerator, "fpsNumerator", "I");
    jt_class_field(env, cls, &fields.fpsDenominator, "fpsDenominator", "I");
    jt_class_field(env, cls, &fields.aspectNumerator, "aspectNumerator", "I");
    jt_class_field(env, cls, &fields.aspectDenominator, "aspectDenominator", "I");
    jt_class_field(env, cls, &fields.colourSpace, "colourSpace", "I");
    jt_class_field(env, cls, &fields.pixelFormat, "pixelFormat", "I");
}

static void setInt(JNIEnv *env, jobject obj, jfieldID field, jint value) {
    if (field != NULL) {
        (*env)->SetIntField(env, obj, field, value);
    }
}

static void setByte(JNIEnv *env, jobject obj, jfieldID field, jbyte value) {
    if (field != NULL) {
        (*env)->SetByteField(env, obj, field, value);
    }
}

void jt_theora_info_publish(JNIEnv *env, jobject info, const th_info *ti) {
    if (info == NULL || ti == NULL) {
        return;
    }
    jclass cls = (*env)->GetObjectClass(env, info);
    lookUp(env, cls);
    (*env)->DeleteLocalRef(env, cls);
    setByte(env, info, fields.versionMajor, (jbyte) ti->version_major);
    setByte(env, info, fields.versionMinor, (jbyte) ti->version_minor);
    setByte(env, info, fields.versionSubMinor, (jbyte) ti->version_subminor);
    setInt(env, info, fields.frameWidth, (jint) ti->frame_width);
    setInt(env, info, fields.frameHeight, (jint) ti->frame_height);
    setInt(env, info, fields.picWidth, (jint) ti->pic_width);
    setInt(env, info, fields.picHeight, (jint) ti->pic_height);
    setInt(env, info, fields.picX, (jint) ti->pic_x);
    setInt(env, info, fields.picY, (jint) ti->pic_y);
    setInt(env, info, fields.fpsNumerator, (jint) ti->fps_numerator);
    setInt(env, info, fields.fpsDenominator, (jint) ti->fps_denominator);
    setInt(env, info, fields.aspectNumerator, (jint) ti->aspect_numerator);
    setInt(env, info, fields.aspectDenominator, (jint) ti->aspect_denominator);
    setInt(env, info, fields.colourSpace, (jint) ti->colorspace);
    setInt(env, info, fields.pixelFormat, (jint) ti->pixel_fmt);
}

/* Static: looks the header fields up once. */
JNIEXPORT void JNICALL Java_jagtheora_theora_TheoraInfo_initFields(JNIEnv *env, jclass cls) {
    lookUp(env, cls);
}

JNIEXPORT void JNICALL Java_jagtheora_theora_TheoraInfo_init(JNIEnv *env, jobject self) {
    th_info *ti = (th_info *) malloc(sizeof(th_info));
    if (ti != NULL) {
        th_info_init(ti);
        jt_set_peer(env, self, ti);
        jt_theora_info_publish(env, self, ti);
    }
}

JNIEXPORT void JNICALL Java_jagtheora_theora_TheoraInfo_clear(JNIEnv *env, jobject self) {
    th_info *ti = (th_info *) jt_peer(env, self);
    if (ti != NULL) {
        th_info_clear(ti);
    }
    jt_drop_peer(env, self);
}

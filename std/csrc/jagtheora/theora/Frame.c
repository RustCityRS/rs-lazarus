/* jagtheora.theora.Frame: an int[] of RGB pixels (`pixels`) DecoderContext.decodeFrame fills. Its
 * size fields are the client's own; the library goes by the decoder's frame size. */

#include "jagtheora.h"

static jfieldID pixelsField;

jfieldID jt_frame_pixels(JNIEnv *env, jobject frame) {
    return jt_field(env, frame, &pixelsField, "pixels", "[I");
}

/* Static: looks `pixels` up once. */
JNIEXPORT void JNICALL Java_jagtheora_theora_Frame_init(JNIEnv *env, jclass cls) {
    jt_class_field(env, cls, &pixelsField, "pixels", "[I");
}

JNIEXPORT void JNICALL Java_jagtheora_theora_Frame_clear(JNIEnv *env, jobject self) {
    jt_set_peer(env, self, NULL);
}

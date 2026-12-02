/* jagtheora.theora.GranulePos: a Theora granule position, held in its `position` long. */

#include "jagtheora.h"

static jfieldID positionField;

jfieldID jt_granule_position(JNIEnv *env, jobject granulePos) {
    return jt_field(env, granulePos, &positionField, "position", "J");
}

/* Static: looks `position` up once. */
JNIEXPORT void JNICALL Java_jagtheora_theora_GranulePos_init(JNIEnv *env, jclass cls) {
    jt_class_field(env, cls, &positionField, "position", "J");
}

JNIEXPORT void JNICALL Java_jagtheora_theora_GranulePos_clear(JNIEnv *env, jobject self) {
    jt_set_peer(env, self, NULL);
}

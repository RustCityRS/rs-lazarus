#include "sw3d.h"

/*
 * The `nativeid` long every sw3d object keeps its C state's address in. Nearly every native starts by
 * reading it, so it goes through the host's one-call pointer field (jni.h GetPointerField) rather than
 * GetObjectClass, GetFieldID and GetLongField. It only ever holds an address or 0.
 */
jlong nativeIdOf(JNIEnv *env, jobject owner) {
    if (owner == NULL) {
        return 0;
    }

    return (jlong) (intptr_t) (*env)->GetPointerField(env, owner, "nativeid");
}

void setNativeId(JNIEnv *env, jobject owner, jlong value) {
    if (owner == NULL) {
        return;
    }

    (*env)->SetPointerField(env, owner, "nativeid", (void *) (intptr_t) value);
}

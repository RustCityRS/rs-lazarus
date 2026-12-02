/* jagtheora.misc.SimplePeer: the `peer` field every jagtheora object keeps its C state in. */

#include <stdint.h>
#include <stdlib.h>

#include "jagtheora.h"

static jfieldID peerField;

jfieldID jt_class_field(JNIEnv *env, jclass cls, jfieldID *cache, const char *name, const char *sig) {
    if (*cache == NULL && cls != NULL) {
        *cache = (*env)->GetFieldID(env, cls, name, sig);
    }
    return *cache;
}

jfieldID jt_field(JNIEnv *env, jobject obj, jfieldID *cache, const char *name, const char *sig) {
    if (*cache == NULL && obj != NULL) {
        jclass cls = (*env)->GetObjectClass(env, obj);
        jt_class_field(env, cls, cache, name, sig);
        (*env)->DeleteLocalRef(env, cls);
    }
    return *cache;
}

/* The C state's address in `peer`, read and written in one host call each (jni.h GetPointerField). */
void *jt_peer(JNIEnv *env, jobject obj) {
    if (obj == NULL) {
        return NULL;
    }
    return (*env)->GetPointerField(env, obj, "peer");
}

void jt_set_peer(JNIEnv *env, jobject obj, void *peer) {
    if (obj != NULL) {
        (*env)->SetPointerField(env, obj, "peer", peer);
    }
}

void *jt_peer_or_new(JNIEnv *env, jobject obj, size_t size) {
    void *peer = jt_peer(env, obj);
    if (peer == NULL && obj != NULL) {
        peer = calloc(1, size);
        if (peer != NULL) {
            jt_set_peer(env, obj, peer);
        }
    }
    return peer;
}

void jt_drop_peer(JNIEnv *env, jobject obj) {
    free(jt_peer(env, obj));
    jt_set_peer(env, obj, NULL);
}

/* Static: looks up `peer` once for every subclass. */
JNIEXPORT void JNICALL Java_jagtheora_misc_SimplePeer_init(JNIEnv *env, jclass cls) {
    jt_class_field(env, cls, &peerField, "peer", "J");
}

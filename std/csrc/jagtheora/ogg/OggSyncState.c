/* jagtheora.ogg.OggSyncState: an ogg_sync_state, which splits the bytes written into it into pages. */

#include <stdlib.h>

#include "jagtheora.h"

JNIEXPORT void JNICALL Java_jagtheora_ogg_OggSyncState_init(JNIEnv *env, jobject self) {
    ogg_sync_state *sync = (ogg_sync_state *) malloc(sizeof(ogg_sync_state));
    if (sync != NULL && ogg_sync_init(sync) == 0) {
        jt_set_peer(env, self, sync);
    } else {
        free(sync);
    }
}

JNIEXPORT void JNICALL Java_jagtheora_ogg_OggSyncState_clear(JNIEnv *env, jobject self) {
    ogg_sync_state *sync = (ogg_sync_state *) jt_peer(env, self);
    if (sync != NULL) {
        ogg_sync_clear(sync);
    }
    jt_drop_peer(env, self);
}

/* Adds the first `length` bytes of `data`. */
JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggSyncState_write(JNIEnv *env, jobject self, jbyteArray data, jint length) {
    ogg_sync_state *sync = (ogg_sync_state *) jt_peer(env, self);
    if (sync == NULL || data == NULL || length < 0) {
        return JNI_FALSE;
    }
    char *buffer = ogg_sync_buffer(sync, length);
    if (buffer == NULL) {
        return JNI_FALSE;
    }
    (*env)->GetByteArrayRegion(env, data, 0, length, (jbyte *) buffer);
    return ogg_sync_wrote(sync, length) == 0 ? JNI_TRUE : JNI_FALSE;
}

/* 1 when a page was read into `page`, 0 when more data is needed, -1 after skipping bad bytes. */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggSyncState_pageOut(JNIEnv *env, jobject self, jobject page) {
    ogg_sync_state *sync = (ogg_sync_state *) jt_peer(env, self);
    ogg_page *og = (ogg_page *) jt_peer_or_new(env, page, sizeof(ogg_page));
    if (sync == NULL || og == NULL) {
        return 0;
    }
    return ogg_sync_pageout(sync, og);
}

JNIEXPORT jlong JNICALL Java_jagtheora_ogg_OggSyncState_pageSeek(JNIEnv *env, jobject self, jobject page) {
    ogg_sync_state *sync = (ogg_sync_state *) jt_peer(env, self);
    ogg_page *og = (ogg_page *) jt_peer_or_new(env, page, sizeof(ogg_page));
    if (sync == NULL || og == NULL) {
        return 0;
    }
    return ogg_sync_pageseek(sync, og);
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggSyncState_reset(JNIEnv *env, jobject self) {
    ogg_sync_state *sync = (ogg_sync_state *) jt_peer(env, self);
    return sync != NULL && ogg_sync_reset(sync) == 0 ? JNI_TRUE : JNI_FALSE;
}

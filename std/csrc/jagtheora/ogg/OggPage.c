/* jagtheora.ogg.OggPage: an ogg_page. Its header and body point into the OggSyncState it came
 * from, and stay valid until that state is next written to. */

#include "jagtheora.h"

static ogg_page *page(JNIEnv *env, jobject self) {
    return (ogg_page *) jt_peer(env, self);
}

JNIEXPORT void JNICALL Java_jagtheora_ogg_OggPage_clear(JNIEnv *env, jobject self) {
    jt_drop_peer(env, self);
}

JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggPage_getVersion(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og == NULL ? 0 : ogg_page_version(og);
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggPage_isContinued(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og != NULL && ogg_page_continued(og) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggPage_isBOS(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og != NULL && ogg_page_bos(og) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggPage_isEOS(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og != NULL && ogg_page_eos(og) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jlong JNICALL Java_jagtheora_ogg_OggPage_getGranulePos(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og == NULL ? -1 : ogg_page_granulepos(og);
}

JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggPage_getSerialNumber(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og == NULL ? 0 : ogg_page_serialno(og);
}

JNIEXPORT jlong JNICALL Java_jagtheora_ogg_OggPage_getPageNumber(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og == NULL ? 0 : ogg_page_pageno(og);
}

JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggPage_getCompletedPackets(JNIEnv *env, jobject self) {
    ogg_page *og = page(env, self);
    return og == NULL ? 0 : ogg_page_packets(og);
}

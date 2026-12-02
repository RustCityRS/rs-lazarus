/* jagtheora.ogg.OggStreamState: an ogg_stream_state, which joins one logical stream's pages into
 * packets. packetOut and packetPeek are overloaded, so they go by their long JNI names. */

#include <stdlib.h>

#include "jagtheora.h"

static ogg_stream_state *stream(JNIEnv *env, jobject self) {
    return (ogg_stream_state *) jt_peer(env, self);
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggStreamState_init(JNIEnv *env, jobject self, jint serial) {
    ogg_stream_state *os = (ogg_stream_state *) malloc(sizeof(ogg_stream_state));
    if (os == NULL) {
        return JNI_FALSE;
    }
    if (ogg_stream_init(os, serial) != 0) {
        free(os);
        return JNI_FALSE;
    }
    jt_set_peer(env, self, os);
    return JNI_TRUE;
}

JNIEXPORT void JNICALL Java_jagtheora_ogg_OggStreamState_clear(JNIEnv *env, jobject self) {
    ogg_stream_state *os = stream(env, self);
    if (os != NULL) {
        ogg_stream_clear(os);
    }
    jt_drop_peer(env, self);
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggStreamState_pageIn(JNIEnv *env, jobject self, jobject page) {
    ogg_stream_state *os = stream(env, self);
    ogg_page *og = (ogg_page *) jt_peer(env, page);
    return os != NULL && og != NULL && ogg_stream_pagein(os, og) == 0 ? JNI_TRUE : JNI_FALSE;
}

/* 1 when a packet was read into `packet`, 0 when the stream needs more pages, -1 after a gap. */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggStreamState_packetOut__Ljagtheora_ogg_OggPacket_2(JNIEnv *env, jobject self, jobject packet) {
    ogg_stream_state *os = stream(env, self);
    ogg_packet *op = (ogg_packet *) jt_peer_or_new(env, packet, sizeof(ogg_packet));
    return os == NULL || op == NULL ? 0 : ogg_stream_packetout(os, op);
}

/* As packetOut(OggPacket), dropping the packet. */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggStreamState_packetOut__(JNIEnv *env, jobject self) {
    ogg_stream_state *os = stream(env, self);
    return os == NULL ? 0 : ogg_stream_packetout(os, NULL);
}

/* As packetOut(OggPacket), leaving the packet in the stream. */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggStreamState_packetPeek__Ljagtheora_ogg_OggPacket_2(JNIEnv *env, jobject self, jobject packet) {
    ogg_stream_state *os = stream(env, self);
    ogg_packet *op = (ogg_packet *) jt_peer_or_new(env, packet, sizeof(ogg_packet));
    return os == NULL || op == NULL ? 0 : ogg_stream_packetpeek(os, op);
}

JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggStreamState_packetPeek__(JNIEnv *env, jobject self) {
    ogg_stream_state *os = stream(env, self);
    return os == NULL ? 0 : ogg_stream_packetpeek(os, NULL);
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggStreamState_isEOS(JNIEnv *env, jobject self) {
    ogg_stream_state *os = stream(env, self);
    return os == NULL || ogg_stream_eos(os) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggStreamState_reset(JNIEnv *env, jobject self) {
    ogg_stream_state *os = stream(env, self);
    return os != NULL && ogg_stream_reset(os) == 0 ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggStreamState_resetSerialNo(JNIEnv *env, jobject self, jint serial) {
    ogg_stream_state *os = stream(env, self);
    return os != NULL && ogg_stream_reset_serialno(os, serial) == 0 ? JNI_TRUE : JNI_FALSE;
}

/* jagtheora.ogg.OggPacket: an ogg_packet. Its data points into the OggStreamState it came from,
 * and stays valid until that state is next read from or written to. */

#include <string.h>

#include "jagtheora.h"

static ogg_packet *packet(JNIEnv *env, jobject self) {
    return (ogg_packet *) jt_peer(env, self);
}

/* Whether the packet starts with `type` and then `magic` (6 bytes): a stream's first header. */
static jboolean startsWith(const ogg_packet *op, unsigned char type, const char *magic) {
    return op != NULL && op->packet != NULL && op->bytes >= 7 && op->packet[0] == type &&
                   memcmp(op->packet + 1, magic, 6) == 0
               ? JNI_TRUE
               : JNI_FALSE;
}

JNIEXPORT void JNICALL Java_jagtheora_ogg_OggPacket_clear(JNIEnv *env, jobject self) {
    jt_drop_peer(env, self);
}

JNIEXPORT jbyteArray JNICALL Java_jagtheora_ogg_OggPacket_getData(JNIEnv *env, jobject self) {
    ogg_packet *op = packet(env, self);
    if (op == NULL) {
        return NULL;
    }
    jsize length = op->packet == NULL || op->bytes < 0 ? 0 : (jsize) op->bytes;
    jbyteArray data = (*env)->NewByteArray(env, length);
    if (data != NULL && length > 0) {
        (*env)->SetByteArrayRegion(env, data, 0, length, (const jbyte *) op->packet);
    }
    return data;
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggPacket_isTheora(JNIEnv *env, jobject self) {
    return startsWith(packet(env, self), 0x80, "theora");
}

JNIEXPORT jboolean JNICALL Java_jagtheora_ogg_OggPacket_isVorbis(JNIEnv *env, jobject self) {
    return startsWith(packet(env, self), 0x01, "vorbis");
}

/* Theora: 1 for a key frame, 0 for another frame, -1 for a header (or no Theora packet). */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggPacket_isKeyFrame(JNIEnv *env, jobject self) {
    ogg_packet *op = packet(env, self);
    return op == NULL ? -1 : th_packet_iskeyframe(op);
}

/* Theora: 1 for a header packet, 0 otherwise. */
JNIEXPORT jint JNICALL Java_jagtheora_ogg_OggPacket_isHeader(JNIEnv *env, jobject self) {
    ogg_packet *op = packet(env, self);
    return op == NULL ? 0 : th_packet_isheader(op);
}

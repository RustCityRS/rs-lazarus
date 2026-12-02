/* jagtheora.theora.SetupInfo: the th_setup_info th_decode_headerin builds from a stream's three
 * headers. It has no state until the first header arrives. */

#include "jagtheora.h"

/* > 0 for a header read, 0 for the first video packet (the headers are complete; the packet is
 * not decoded), < 0 for an error. TheoraInfo's fields follow what has been read. */
JNIEXPORT jint JNICALL Java_jagtheora_theora_SetupInfo_decodeHeader(JNIEnv *env, jobject self, jobject info, jobject comment, jobject packet) {
    th_info *ti = (th_info *) jt_peer(env, info);
    th_comment *tc = (th_comment *) jt_peer(env, comment);
    ogg_packet *op = (ogg_packet *) jt_peer(env, packet);
    if (ti == NULL || tc == NULL || op == NULL) {
        return TH_EFAULT;
    }
    th_setup_info *setup = (th_setup_info *) jt_peer(env, self);
    int result = th_decode_headerin(ti, tc, &setup, op);
    jt_set_peer(env, self, setup);
    jt_theora_info_publish(env, info, ti);
    return result;
}

JNIEXPORT void JNICALL Java_jagtheora_theora_SetupInfo_clear(JNIEnv *env, jobject self) {
    th_setup_free((th_setup_info *) jt_peer(env, self));
    jt_set_peer(env, self, NULL);
}

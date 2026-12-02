/* jagtheora.theora.DecoderContext: a th_dec_ctx, made from a stream's complete headers, that turns
 * video packets into frames. */

#include <stdlib.h>

#include "jagtheora.h"

static JtDecoder *decoder(JNIEnv *env, jobject self) {
    return (JtDecoder *) jt_peer(env, self);
}

/* Leaves the object without state (which the client takes as an error) when the headers do not
 * describe a stream libtheora can decode. */
JNIEXPORT void JNICALL Java_jagtheora_theora_DecoderContext_init(JNIEnv *env, jobject self, jobject info, jobject setup) {
    th_info *ti = (th_info *) jt_peer(env, info);
    if (ti == NULL) {
        return;
    }
    JtDecoder *dec = (JtDecoder *) calloc(1, sizeof(JtDecoder));
    if (dec == NULL) {
        return;
    }
    dec->decoder = th_decode_alloc(ti, (th_setup_info *) jt_peer(env, setup));
    if (dec->decoder == NULL) {
        free(dec);
        return;
    }
    dec->width = (int) ti->frame_width;
    dec->height = (int) ti->frame_height;
    jt_set_peer(env, self, dec);
}

JNIEXPORT void JNICALL Java_jagtheora_theora_DecoderContext_clear(JNIEnv *env, jobject self) {
    JtDecoder *dec = decoder(env, self);
    if (dec != NULL) {
        th_decode_free(dec->decoder);
        free(dec->rgb);
    }
    jt_drop_peer(env, self);
}

/* 0 for a frame decoded, TH_DUPFRAME for a repeat of the last one, < 0 for an error. The packet's
 * granule position goes into `granulePos`. */
JNIEXPORT jint JNICALL Java_jagtheora_theora_DecoderContext_decodePacketIn(JNIEnv *env, jobject self, jobject packet, jobject granulePos) {
    JtDecoder *dec = decoder(env, self);
    ogg_packet *op = (ogg_packet *) jt_peer(env, packet);
    if (dec == NULL || op == NULL) {
        return TH_EFAULT;
    }
    ogg_int64_t granule = -1;
    int result = th_decode_packetin(dec->decoder, op, &granule);
    jfieldID position = jt_granule_position(env, granulePos);
    if (granulePos != NULL && position != NULL) {
        (*env)->SetLongField(env, granulePos, position, granule);
    }
    return result;
}

static ogg_int64_t granuleOf(JNIEnv *env, jobject granulePos) {
    jfieldID position = jt_granule_position(env, granulePos);
    return granulePos == NULL || position == NULL ? -1 : (*env)->GetLongField(env, granulePos, position);
}

/* The frame index of a granule position. */
JNIEXPORT jlong JNICALL Java_jagtheora_theora_DecoderContext_granuleFrame(JNIEnv *env, jobject self, jobject granulePos) {
    JtDecoder *dec = decoder(env, self);
    return dec == NULL ? -1 : th_granule_frame(dec->decoder, granuleOf(env, granulePos));
}

/* The time in seconds at which a granule position's frame ends. */
JNIEXPORT jdouble JNICALL Java_jagtheora_theora_DecoderContext_granuleTime(JNIEnv *env, jobject self, jobject granulePos) {
    JtDecoder *dec = decoder(env, self);
    return dec == NULL ? -1 : th_granule_time(dec->decoder, granuleOf(env, granulePos));
}

static inline jint clamp255(int v) {
    return v < 0 ? 0 : v > 255 ? 255 : v;
}

/* The last decoded frame as opaque RGB (BT.601, video range) into `frame`'s pixels: the whole
 * frame_width x frame_height frame, row by row. 0, or < 0 for an error. */
JNIEXPORT jint JNICALL Java_jagtheora_theora_DecoderContext_decodeFrame(JNIEnv *env, jobject self, jobject frame) {
    JtDecoder *dec = decoder(env, self);
    if (dec == NULL) {
        return TH_EFAULT;
    }
    th_ycbcr_buffer ycbcr;
    int result = th_decode_ycbcr_out(dec->decoder, ycbcr);
    if (result != 0) {
        return result;
    }
    jfieldID pixelsField = jt_frame_pixels(env, frame);
    jintArray pixels = frame == NULL || pixelsField == NULL ? NULL : (jintArray) (*env)->GetObjectField(env, frame, pixelsField);
    if (pixels == NULL) {
        return TH_EFAULT;
    }
    const int width = dec->width;
    const int height = dec->height;
    if (dec->rgb == NULL) {
        dec->rgb = (jint *) malloc((size_t) width * (size_t) height * sizeof(jint));
        if (dec->rgb == NULL) {
            return TH_EFAULT;
        }
    }
    const int xShift = ycbcr[1].width < ycbcr[0].width;
    const int yShift = ycbcr[1].height < ycbcr[0].height;
    for (int y = 0; y < height; y++) {
        const unsigned char *luma = ycbcr[0].data + (ptrdiff_t) y * ycbcr[0].stride;
        const unsigned char *cb = ycbcr[1].data + (ptrdiff_t) (y >> yShift) * ycbcr[1].stride;
        const unsigned char *cr = ycbcr[2].data + (ptrdiff_t) (y >> yShift) * ycbcr[2].stride;
        jint *out = dec->rgb + (size_t) y * (size_t) width;
        for (int x = 0; x < width; x++) {
            const int l = 298 * (luma[x] - 16);
            const int u = cb[x >> xShift] - 128;
            const int v = cr[x >> xShift] - 128;
            const jint r = clamp255((l + 409 * v + 128) >> 8);
            const jint g = clamp255((l - 100 * u - 208 * v + 128) >> 8);
            const jint b = clamp255((l + 516 * u + 128) >> 8);
            out[x] = (jint) (0xff000000u | (uint32_t) (r << 16) | (uint32_t) (g << 8) | (uint32_t) b);
        }
    }
    jsize length = (*env)->GetArrayLength(env, pixels);
    jsize count = width * height < length ? width * height : length;
    (*env)->SetIntArrayRegion(env, pixels, 0, count, dec->rgb);
    (*env)->DeleteLocalRef(env, pixels);
    return 0;
}

JNIEXPORT jint JNICALL Java_jagtheora_theora_DecoderContext_getMaxPostProcessingLevel(JNIEnv *env, jobject self) {
    JtDecoder *dec = decoder(env, self);
    int level = 0;
    if (dec != NULL && th_decode_ctl(dec->decoder, TH_DECCTL_GET_PPLEVEL_MAX, &level, sizeof(level)) != 0) {
        level = 0;
    }
    return level;
}

JNIEXPORT jint JNICALL Java_jagtheora_theora_DecoderContext_setPostProcessingLevel(JNIEnv *env, jobject self, jint level) {
    JtDecoder *dec = decoder(env, self);
    int value = level;
    return dec == NULL ? TH_EFAULT : th_decode_ctl(dec->decoder, TH_DECCTL_SET_PPLEVEL, &value, sizeof(value));
}

JNIEXPORT jint JNICALL Java_jagtheora_theora_DecoderContext_setGranulePosition(JNIEnv *env, jobject self, jlong granule) {
    JtDecoder *dec = decoder(env, self);
    ogg_int64_t value = granule;
    return dec == NULL ? TH_EFAULT : th_decode_ctl(dec->decoder, TH_DECCTL_SET_GRANPOS, &value, sizeof(value));
}

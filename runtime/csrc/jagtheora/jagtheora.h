/*
 * jagtheora: Jagex's JNI binding of Xiph's Ogg, Theora and Vorbis decoders (`xiph/`), one source
 * file per Java class at its package path.
 *
 * Every class extends jagtheora.misc.SimplePeer, whose `peer` long holds the address of the C state
 * the object stands for (0 when it has none). Natives reach Java fields by their JVM names, which
 * the client keeps unobfuscated because this library uses them: `peer`, `Frame.pixels`,
 * `GranulePos.position` and the header fields of TheoraInfo and VorbisInfo.
 */

#ifndef JAGTHEORA_H
#define JAGTHEORA_H

#include <stddef.h>

#include <ogg/ogg.h>
#include <theora/theoradec.h>
#include <vorbis/codec.h>

#include "jni.h"

/* SimplePeer.peer of `obj`: its C state, or NULL. */
void *jt_peer(JNIEnv *env, jobject obj);
void jt_set_peer(JNIEnv *env, jobject obj, void *peer);
/* The C state of `obj`, made zeroed (`size` bytes) when it has none yet: OggPage and OggPacket
 * objects start empty and get theirs when a page or packet is first read into them. */
void *jt_peer_or_new(JNIEnv *env, jobject obj, size_t size);
/* Frees the C state of `obj` (after the caller has cleared it) and sets `peer` to 0. */
void jt_drop_peer(JNIEnv *env, jobject obj);

/* The field `name` (`sig`) of `cls`, or of `obj`'s class, looked up once into `*cache`. */
jfieldID jt_class_field(JNIEnv *env, jclass cls, jfieldID *cache, const char *name, const char *sig);
jfieldID jt_field(JNIEnv *env, jobject obj, jfieldID *cache, const char *name, const char *sig);

/* TheoraInfo's Java fields, from its th_info (after a header has been read into it). */
void jt_theora_info_publish(JNIEnv *env, jobject info, const th_info *ti);
/* VorbisInfo's Java fields, from its vorbis_info. */
void jt_vorbis_info_publish(JNIEnv *env, jobject info, const vorbis_info *vi);
/* Frame.pixels and GranulePos.position. */
jfieldID jt_frame_pixels(JNIEnv *env, jobject frame);
jfieldID jt_granule_position(JNIEnv *env, jobject granulePos);

/* DecoderContext's C state. */
typedef struct {
    th_dec_ctx *decoder;
    int width;
    int height;
    jint *rgb;
} JtDecoder;

#endif

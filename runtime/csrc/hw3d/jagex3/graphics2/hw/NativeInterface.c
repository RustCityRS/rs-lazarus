/*
 * jagex3.graphics2.hw.NativeInterface: fills the X toolkits' (Direct3D, GLX) mapped vertex buffers
 * with model positions, colours (lit or not), normals and texture coordinates.
 *
 * The buffers are client native memory (`dest`, a heap buffer or mapped GL buffer), written in place.
 * The arithmetic follows client-ts's port of the same buffers (src/toolkit/x/XModel.ts
 * buildVertexBuffers and XToolkit.faceColour): colours come from the client's HSL palette at
 * brightness 0.7, blended toward grey by each texture's intensity and brightened by its
 * brightness, then lit by the sun (diffuse in front, specular behind) over the ambient level.
 * The renderer (XToolkit's, passed to init) is 0 for Direct3D and 1 for GLX: GLX takes RGBA where
 * Direct3D takes BGRA, so for it the red and blue channels swap.
 * Float expressions are evaluated in single precision step by step, as the Java code does.
 */

#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "jni.h"
#include "native_memory.h"

#ifdef __wasm_simd128__
#include <wasm_simd128.h>
#endif

#define GLX 1

typedef struct {
    int renderer;
    const int32_t *palette;
    /* Per texture: intensity, brightness. */
    int8_t *textures;
    int textureCount;
    /* Sun direction (0..2), colour (3..5), ambient (6), diffuse (7), specular (8). */
    float light[9];
} State;

/* The State lives at the address in the interface's `peer` long (jni.h GetPointerField: one host call). */
static State *peerOf(JNIEnv *env, jobject self) {
    return (State *) (*env)->GetPointerField(env, self, "peer");
}

static void setPeer(JNIEnv *env, jobject self, State *state) {
    (*env)->SetPointerField(env, self, "peer", state);
}

static void throwNew(JNIEnv *env, const char *cls, const char *msg) {
    jclass c = (*env)->FindClass(env, cls);
    (*env)->ThrowNew(env, c, msg);
    (*env)->DeleteLocalRef(env, c);
}

static State *stateOf(JNIEnv *env, jobject self) {
    State *state = peerOf(env, self);
    if (state == NULL) {
        throwNew(env, "java/lang/IllegalStateException", "NativeInterface released");
    }
    return state;
}

/* The client's HSL palette (RunetekColour.makeHslPalette), optionally with red and blue swapped. */
static const int32_t *hslPalette(double brightness, int bgr) {
    static int32_t *palettes[2];
    if (palettes[bgr] != NULL) {
        return palettes[bgr];
    }
    int32_t *palette = (int32_t *) malloc(65536 * sizeof(int32_t));
    if (palette == NULL) {
        return NULL;
    }
    for (int i = 0; i < 65536; i++) {
        const double hue = ((i >> 10) & 63) / 64.0 + 0.0078125;
        const double saturation = ((i >> 7) & 7) / 8.0 + 0.0625;
        const double lightness = (i & 127) / 128.0;
        double r = lightness, g = lightness, b = lightness;
        if (saturation != 0) {
            const double q = lightness >= 0.5 ? saturation + lightness - saturation * lightness : lightness * (saturation + 1);
            const double p = lightness * 2 - q;
            double channels[3];
            double red = hue + 0.3333333333333333;
            if (red > 1) red--;
            double blue = hue - 0.3333333333333333;
            if (blue < 0) blue++;
            const double ts[3] = { red, hue, blue };
            for (int c = 0; c < 3; c++) {
                const double t = ts[c];
                if (t * 6 < 1) channels[c] = p + (q - p) * 6 * t;
                else if (t * 2 < 1) channels[c] = q;
                else if (t * 3 < 2) channels[c] = p + (q - p) * (0.6666666666666666 - t) * 6;
                else channels[c] = p;
            }
            r = channels[0];
            g = channels[1];
            b = channels[2];
        }
        const int32_t red = (int32_t) trunc(pow(r, brightness) * 256);
        const int32_t green = (int32_t) trunc(pow(g, brightness) * 256);
        const int32_t blue = (int32_t) trunc(pow(b, brightness) * 256);
        const uint32_t rgb = (uint32_t) blue + ((uint32_t) red << 16) + ((uint32_t) green << 8);
        palette[i] = (int32_t) (bgr ? (rgb & 0xff00ff00u) | ((rgb >> 16) & 255) | ((rgb & 255) << 16) : rgb);
    }
    palettes[bgr] = palette;
    return palette;
}

/* A face's colour (0xRRGGBB, or 0xBBGGRR for GLX) at `ambient`, tinted by its texture. */
static int32_t faceColour(const State *state, int hsl, int material, int ambient) {
    uint32_t level = ((uint32_t) (hsl & 127) * (uint32_t) ambient) >> 7; /* wraps as Math.imul */
    level = level < 2 ? 2 : level > 126 ? 126 : level;
    const int32_t rgb = state->palette[(hsl & 0xff80) | (int) level] & 0xffffff;
    const int texture = material & 0xffff;
    if (texture == 0xffff || texture >= state->textureCount) return rgb;
    const int factor = state->textures[texture * 2] & 255;
    const int gain = 256 + (state->textures[texture * 2 + 1] & 255);
    const int grey = ambient < 0 ? 255 : ambient * 2 < 255 ? ambient * 2 : 255;
#define MIX(c) ((((((c) * (256 - factor) + grey * factor) >> 8) * gain) >> 8) < 255 ? (((((c) * (256 - factor) + grey * factor) >> 8) * gain) >> 8) : 255)
    const int r = MIX(rgb >> 16), g = MIX((rgb >> 8) & 255), b = MIX(rgb & 255);
#undef MIX
    return (r << 16) | (g << 8) | b;
}

/* ---- the client's arrays, copied into scratch memory (one slot per array a native reads) ---- */

enum { SLOTS = 8 };
static struct {
    void *data;
    size_t capacity;
} scratch[SLOTS];

typedef struct {
    const void *data;
    jsize length;
} Array;

/* All of `array` (elements `elem` bytes long) in scratch slot `i`. */
static Array fetch(JNIEnv *env, jarray array, int i, size_t elem) {
    Array out = { NULL, 0 };
    if (array == NULL) return out;
    jsize length = (*env)->GetArrayCopy(env, array, scratch[i].data, (jsize) (scratch[i].capacity / elem));
    if ((size_t) length * elem > scratch[i].capacity) {
        size_t capacity = scratch[i].capacity == 0 ? 4096 : scratch[i].capacity;
        while (capacity < (size_t) length * elem) capacity *= 2;
        free(scratch[i].data);
        scratch[i].data = malloc(capacity);
        scratch[i].capacity = scratch[i].data == NULL ? 0 : capacity;
        if (scratch[i].data == NULL) {
            throwNew(env, "java/lang/OutOfMemoryError", "hw3d scratch");
            return out;
        }
        length = (*env)->GetArrayCopy(env, array, scratch[i].data, (jsize) (scratch[i].capacity / elem));
    }
    if (length <= 0) return out;
    out.data = scratch[i].data;
    out.length = length;
    return out;
}

/* An element, or 0 past the end: what the checked paths read for indices the arrays do not have. */
#define AT(array, type, index) ((index) >= 0 && (index) < (array).length ? ((const type *) (array).data)[index] : (type) 0)

/* The largest of `count` unsigned 16-bit indices (-1 for none). */
static int maxIndex(const jshort *indices, int count) {
    int i = 0, max = -1;
#ifdef __wasm_simd128__
    if (count >= 8) {
        v128_t m = wasm_i16x8_splat(0);
        for (; i + 8 <= count; i += 8) m = wasm_u16x8_max(m, wasm_v128_load(indices + i));
        m = wasm_u16x8_max(m, wasm_i32x4_shuffle(m, m, 2, 3, 0, 1));
        m = wasm_u16x8_max(m, wasm_i32x4_shuffle(m, m, 1, 0, 3, 2));
        m = wasm_u16x8_max(m, wasm_i16x8_shuffle(m, m, 1, 0, 3, 2, 5, 4, 7, 6));
        max = wasm_u16x8_extract_lane(m, 0);
    }
#endif
    for (; i < count; i++) {
        const int v = indices[i] & 0xffff;
        if (v > max) max = v;
    }
    return max;
}

/* The `count` vertices' bytes at `dest + offset`, `stride` apart, each `elem` long; NULL (with an
 * exception) when they are not all inside one block of native memory. */
static uint8_t *destination(JNIEnv *env, jlong dest, int offset, int stride, int count, int elem) {
    const int64_t needed = (int64_t) offset + (int64_t) stride * (count > 1 ? count - 1 : 0) + (count > 0 ? elem : 0);
    if (dest < 0 || dest > UINT32_MAX || needed < 0 || needed > UINT32_MAX || !native_owns((uint32_t) dest, (uint32_t) needed)) {
        throwNew(env, "java/lang/RuntimeException", "native access outside any allocation");
        return NULL;
    }
    return (uint8_t *) (uintptr_t) dest + offset;
}

static inline void putFloat(uint8_t *p, float v) {
    memcpy(p, &v, sizeof v);
}

static inline void putWord(uint8_t *p, uint32_t v) {
    memcpy(p, &v, sizeof v);
}

/* max(0, min(255, v)) truncated, NaN as 0: how Java stores the float into the byte. */
static inline uint32_t clampByte(float v) {
    if (!(v > 0)) return 0;
    if (v > 255) return 255;
    return (uint32_t) (int) v;
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_init(JNIEnv *env, jobject self, jint textureCount, jint renderer) {
    State *state = (State *) calloc(1, sizeof(State));
    int count = textureCount > 0 ? textureCount : 0;
    if (state != NULL) {
        state->textures = (int8_t *) calloc((size_t) count * 2 + 1, 1);
        state->palette = hslPalette(0.7, renderer == GLX);
    }
    if (state == NULL || state->textures == NULL || state->palette == NULL) {
        if (state != NULL) free(state->textures);
        free(state);
        throwNew(env, "java/lang/OutOfMemoryError", "hw3d");
        return;
    }
    state->renderer = renderer;
    state->textureCount = count;
    const float light[9] = { 0, 0, 1, 1, 1, 1, 1, -1, -1 };
    memcpy(state->light, light, sizeof light);
    setPeer(env, self, state);
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_release(JNIEnv *env, jobject self) {
    State *state = peerOf(env, self);
    if (state != NULL) {
        free(state->textures);
        free(state);
    }
    setPeer(env, self, NULL);
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_initTextureMetrics(JNIEnv *env, jobject self, jint texture, jbyte intensity, jbyte brightness) {
    State *state = stateOf(env, self);
    if (state == NULL || texture < 0 || texture >= state->textureCount) return;
    state->textures[texture * 2] = intensity;
    state->textures[texture * 2 + 1] = brightness;
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_setSunColour(JNIEnv *env, jobject self, jfloat r, jfloat g, jfloat b, jfloat diffuse, jfloat specular) {
    State *state = stateOf(env, self);
    if (state == NULL) return;
    state->light[3] = r;
    state->light[4] = g;
    state->light[5] = b;
    state->light[7] = diffuse;
    state->light[8] = specular;
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_setSunDirection(JNIEnv *env, jobject self, jfloat x, jfloat y, jfloat z) {
    State *state = stateOf(env, self);
    if (state == NULL) return;
    state->light[0] = x;
    state->light[1] = y;
    state->light[2] = z;
}

JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_setAmbient(JNIEnv *env, jobject self, jfloat ambient) {
    State *state = stateOf(env, self);
    if (state != NULL) state->light[6] = ambient;
}

/* Three floats per vertex. */
JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_copyPositions(JNIEnv *env, jobject self, jintArray xs, jintArray ys, jintArray zs, jshortArray sources, jint offset, jint stride, jint count, jlong dest) {
    (void) self;
    uint8_t *out = destination(env, dest, offset, stride, count, 12);
    if (out == NULL || count <= 0) return;
    const Array x = fetch(env, xs, 0, 4), y = fetch(env, ys, 1, 4), z = fetch(env, zs, 2, 4);
    const Array source = fetch(env, sources, 3, 2);
    const jint *px = (const jint *) x.data, *py = (const jint *) y.data, *pz = (const jint *) z.data;
    if (source.length >= count) {
        const int max = maxIndex((const jshort *) source.data, count);
        if (max < x.length && max < y.length && max < z.length) {
            const jshort *s = (const jshort *) source.data;
            for (int i = 0; i < count; i++, out += stride) {
                const int v = s[i] & 0xffff;
                putFloat(out, (float) px[v]);
                putFloat(out + 4, (float) py[v]);
                putFloat(out + 8, (float) pz[v]);
            }
            return;
        }
    }
    for (int i = 0; i < count; i++, out += stride) {
        const int v = AT(source, jshort, i) & 0xffff;
        putFloat(out, v < x.length ? (float) px[v] : NAN);
        putFloat(out + 4, v < y.length ? (float) py[v] : NAN);
        putFloat(out + 8, v < z.length ? (float) pz[v] : NAN);
    }
}

/* A face's colour and opacity: the last face's, while it repeats (about three vertices a face). */
typedef struct {
    int face;
    int32_t rgb;
    uint32_t alpha;
} FaceMemo;

static inline void faceOf(FaceMemo *memo, const State *state, int face, const jshort *colours, const jbyte *alphas, const jshort *materials, int ambient) {
    if (face == memo->face) return;
    memo->face = face;
    memo->rgb = faceColour(state, colours[face], materials != NULL ? materials[face] : -1, ambient);
    memo->alpha = alphas != NULL ? (uint32_t) (255 - (alphas[face] & 255)) : 255;
}

/* Four bytes per vertex: the unlit face colour and its opacity. */
JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_copyColours(JNIEnv *env, jobject self, jshortArray colourArray, jbyteArray alphaArray, jshortArray materialArray, jint ambient, jshortArray faceArray, jint offset, jint stride, jint count, jlong dest) {
    const State *state = stateOf(env, self);
    if (state == NULL) return;
    uint8_t *out = destination(env, dest, offset, stride, count, 4);
    if (out == NULL || count <= 0) return;
    const Array colours = fetch(env, colourArray, 0, 2), alphas = fetch(env, alphaArray, 1, 1);
    const Array materials = fetch(env, materialArray, 2, 2), faces = fetch(env, faceArray, 3, 2);
    if (faces.length >= count) {
        const int max = maxIndex((const jshort *) faces.data, count);
        if (max < colours.length && (alphaArray == NULL || max < alphas.length) && (materialArray == NULL || max < materials.length)) {
            const jshort *f = (const jshort *) faces.data;
            const jbyte *a = alphaArray != NULL ? (const jbyte *) alphas.data : NULL;
            const jshort *mat = materialArray != NULL ? (const jshort *) materials.data : NULL;
            FaceMemo memo = { -1, 0, 0 };
            for (int i = 0; i < count; i++, out += stride) {
                faceOf(&memo, state, f[i] & 0xffff, (const jshort *) colours.data, a, mat, ambient);
                putWord(out, ((uint32_t) memo.rgb & 0xffffff) | memo.alpha << 24);
            }
            return;
        }
    }
    for (int i = 0; i < count; i++, out += stride) {
        const int face = AT(faces, jshort, i) & 0xffff;
        const int32_t rgb = faceColour(state, AT(colours, jshort, face), materialArray != NULL ? AT(materials, jshort, face) : -1, ambient);
        out[0] = (uint8_t) rgb;
        out[1] = (uint8_t) (rgb >> 8);
        out[2] = (uint8_t) (rgb >> 16);
        out[3] = alphaArray != NULL ? (uint8_t) (255 - (AT(alphas, jbyte, face) & 255)) : 255;
    }
}

/* The sun as copyLighting uses it, read once per call. */
typedef struct {
    float x, y, z, ambient, front, back, lo, green, hi;
} Sun;

static inline uint32_t litWord(const Sun *sun, int32_t rgb, uint32_t alpha, int nx, int ny, int nz, int m) {
    float dot = sun->x * (float) nx + sun->y * (float) ny;
    dot = dot + sun->z * (float) nz;
    dot = m != 0 ? dot / (float) (m * 256) : dot * (1.0f / 384.0f);
    const float gain = sun->ambient + dot * (dot < 0 ? sun->back : sun->front);
    return clampByte((float) (rgb & 255) * sun->lo * gain) | clampByte((float) ((rgb >> 8) & 255) * sun->green * gain) << 8 |
           clampByte((float) ((rgb >> 16) & 255) * sun->hi * gain) << 16 | alpha << 24;
}

#ifdef __wasm_simd128__
/* Four unsigned bytes, widened to 32-bit lanes. */
static inline v128_t loadBytes4(const uint8_t *p) {
    return wasm_u32x4_extend_low_u16x8(wasm_u16x8_extend_low_u8x16(wasm_v128_load32_zero(p)));
}

/* One colour channel of four vertices: clamp((channel * light) * gain), as clampByte does it. */
static inline v128_t litChannel(v128_t colour, int shift, v128_t light, v128_t gain) {
    const v128_t channel = wasm_f32x4_convert_i32x4(wasm_v128_and(wasm_i32x4_shr(colour, shift), wasm_i32x4_splat(255)));
    const v128_t value = wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_mul(wasm_f32x4_mul(channel, light), gain));
    return wasm_i32x4_min(wasm_i32x4_max(value, wasm_i32x4_splat(0)), wasm_i32x4_splat(255));
}
#endif

/* Four bytes per vertex: the face colour lit by the sun at the vertex normal. */
JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_copyLighting(JNIEnv *env, jobject self, jshortArray colourArray, jbyteArray alphaArray, jshortArray materialArray, jshortArray nxArray, jshortArray nyArray, jshortArray nzArray, jbyteArray magnitudeArray, jint ambient, jint contrast, jshortArray faceArray, jint offset, jint stride, jint count, jlong dest) {
    const State *state = stateOf(env, self);
    if (state == NULL) return;
    uint8_t *out = destination(env, dest, offset, stride, count, 4);
    if (out == NULL || count <= 0) return;
    const Array colours = fetch(env, colourArray, 0, 2), alphas = fetch(env, alphaArray, 1, 1);
    const Array materials = fetch(env, materialArray, 2, 2), faces = fetch(env, faceArray, 3, 2);
    const Array nx = fetch(env, nxArray, 4, 2), ny = fetch(env, nyArray, 5, 2), nz = fetch(env, nzArray, 6, 2);
    const Array magnitudes = fetch(env, magnitudeArray, 7, 1);
    const float *light = state->light;
    const Sun sun = {
        light[0], light[1], light[2], light[6],
        (light[7] * 768.0f) / (float) contrast,
        (light[8] * 768.0f) / (float) contrast,
        state->renderer == GLX ? light[3] : light[5],
        light[4],
        state->renderer == GLX ? light[5] : light[3],
    };
    if (faces.length >= count && nx.length >= count && ny.length >= count && nz.length >= count && magnitudes.length >= count) {
        const int max = maxIndex((const jshort *) faces.data, count);
        if (max < colours.length && (alphaArray == NULL || max < alphas.length) && (materialArray == NULL || max < materials.length)) {
            const jshort *f = (const jshort *) faces.data, *px = (const jshort *) nx.data, *py = (const jshort *) ny.data, *pz = (const jshort *) nz.data;
            const uint8_t *pm = (const uint8_t *) magnitudes.data;
            const jshort *c = (const jshort *) colours.data, *mat = materialArray != NULL ? (const jshort *) materials.data : NULL;
            const jbyte *a = alphaArray != NULL ? (const jbyte *) alphas.data : NULL;
            FaceMemo memo = { -1, 0, 0 };
            int i = 0;
#ifdef __wasm_simd128__
            // Four vertices at a time; each lane takes the same single-precision steps as litWord.
            const v128_t sx = wasm_f32x4_splat(sun.x), sy = wasm_f32x4_splat(sun.y), sz = wasm_f32x4_splat(sun.z);
            const v128_t amb = wasm_f32x4_splat(sun.ambient), front = wasm_f32x4_splat(sun.front), back = wasm_f32x4_splat(sun.back);
            const v128_t lo = wasm_f32x4_splat(sun.lo), green = wasm_f32x4_splat(sun.green), hi = wasm_f32x4_splat(sun.hi);
            const v128_t inv384 = wasm_f32x4_splat(1.0f / 384.0f), zero = wasm_i32x4_splat(0);
            for (; i + 4 <= count; i += 4) {
                int32_t rgb[4];
                uint32_t alpha[4];
                for (int k = 0; k < 4; k++) {
                    faceOf(&memo, state, f[i + k] & 0xffff, c, a, mat, ambient);
                    rgb[k] = memo.rgb;
                    alpha[k] = memo.alpha;
                }
                const v128_t m = loadBytes4(pm + i);
                const v128_t x = wasm_f32x4_mul(sx, wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(px + i)));
                const v128_t y = wasm_f32x4_mul(sy, wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(py + i)));
                const v128_t z = wasm_f32x4_mul(sz, wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(pz + i)));
                v128_t dot = wasm_f32x4_add(wasm_f32x4_add(x, y), z);
                dot = wasm_v128_bitselect(wasm_f32x4_div(dot, wasm_f32x4_convert_i32x4(wasm_i32x4_shl(m, 8))), wasm_f32x4_mul(dot, inv384), wasm_i32x4_ne(m, zero));
                const v128_t gain = wasm_f32x4_add(amb, wasm_f32x4_mul(dot, wasm_v128_bitselect(back, front, wasm_f32x4_lt(dot, wasm_f32x4_splat(0)))));
                const v128_t colour = wasm_v128_load(rgb);
                const v128_t word = wasm_v128_or(
                    wasm_v128_or(litChannel(colour, 0, lo, gain), wasm_i32x4_shl(litChannel(colour, 8, green, gain), 8)),
                    wasm_v128_or(wasm_i32x4_shl(litChannel(colour, 16, hi, gain), 16), wasm_i32x4_shl(wasm_v128_load(alpha), 24)));
                uint8_t *o = out + (ptrdiff_t) i * stride;
                wasm_v128_store32_lane(o, word, 0);
                wasm_v128_store32_lane(o + stride, word, 1);
                wasm_v128_store32_lane(o + 2 * stride, word, 2);
                wasm_v128_store32_lane(o + 3 * stride, word, 3);
            }
#endif
            for (; i < count; i++) {
                faceOf(&memo, state, f[i] & 0xffff, c, a, mat, ambient);
                putWord(out + (ptrdiff_t) i * stride, litWord(&sun, memo.rgb, memo.alpha, px[i], py[i], pz[i], pm[i]));
            }
            return;
        }
    }
    for (int i = 0; i < count; i++, out += stride) {
        const int face = AT(faces, jshort, i) & 0xffff;
        const int32_t rgb = faceColour(state, AT(colours, jshort, face), materialArray != NULL ? AT(materials, jshort, face) : -1, ambient);
        const uint32_t alpha = alphaArray != NULL ? (uint32_t) (255 - (AT(alphas, jbyte, face) & 255)) : 255;
        putWord(out, litWord(&sun, rgb, alpha, AT(nx, jshort, i), AT(ny, jshort, i), AT(nz, jshort, i), AT(magnitudes, jbyte, i) & 255));
    }
}

#ifdef __wasm_simd128__
/* The three floats of lane `k` of x, y and z at `o`. */
#define STORE_NORMAL(o, x, y, z, k) \
    do { \
        wasm_v128_store32_lane((o), (x), k); \
        wasm_v128_store32_lane((o) + 4, (y), k); \
        wasm_v128_store32_lane((o) + 8, (z), k); \
    } while (0)
#endif

/* Three floats per vertex: the normal scaled by `scale / magnitude` (`zeroScale` without one). */
JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_copyNormals(JNIEnv *env, jobject self, jshortArray nxArray, jshortArray nyArray, jshortArray nzArray, jbyteArray magnitudeArray, jfloat scale, jfloat zeroScale, jint offset, jint stride, jint count, jlong dest) {
    (void) self;
    uint8_t *out = destination(env, dest, offset, stride, count, 12);
    if (out == NULL || count <= 0) return;
    const Array nx = fetch(env, nxArray, 0, 2), ny = fetch(env, nyArray, 1, 2), nz = fetch(env, nzArray, 2, 2);
    const Array magnitudes = fetch(env, magnitudeArray, 3, 1);
    if (nx.length >= count && ny.length >= count && nz.length >= count && magnitudes.length >= count) {
        const jshort *px = (const jshort *) nx.data, *py = (const jshort *) ny.data, *pz = (const jshort *) nz.data;
        const uint8_t *pm = (const uint8_t *) magnitudes.data;
        int i = 0;
#ifdef __wasm_simd128__
        const v128_t scaleV = wasm_f32x4_splat(scale), zeroV = wasm_f32x4_splat(zeroScale), zero = wasm_i32x4_splat(0);
        for (; i + 4 <= count; i += 4) {
            const v128_t m = loadBytes4(pm + i);
            const v128_t s = wasm_v128_bitselect(wasm_f32x4_div(scaleV, wasm_f32x4_convert_i32x4(m)), zeroV, wasm_i32x4_ne(m, zero));
            const v128_t x = wasm_f32x4_mul(wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(px + i)), s);
            const v128_t y = wasm_f32x4_mul(wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(py + i)), s);
            const v128_t z = wasm_f32x4_mul(wasm_f32x4_convert_i32x4(wasm_i32x4_load16x4(pz + i)), s);
            uint8_t *o = out + (ptrdiff_t) i * stride;
            STORE_NORMAL(o, x, y, z, 0);
            STORE_NORMAL(o + stride, x, y, z, 1);
            STORE_NORMAL(o + 2 * stride, x, y, z, 2);
            STORE_NORMAL(o + 3 * stride, x, y, z, 3);
        }
#endif
        for (; i < count; i++) {
            const int m = pm[i];
            const float s = m != 0 ? scale / (float) m : zeroScale;
            uint8_t *o = out + (ptrdiff_t) i * stride;
            putFloat(o, (float) px[i] * s);
            putFloat(o + 4, (float) py[i] * s);
            putFloat(o + 8, (float) pz[i] * s);
        }
        return;
    }
    for (int i = 0; i < count; i++, out += stride) {
        const int m = AT(magnitudes, jbyte, i) & 255;
        const float s = m != 0 ? scale / (float) m : zeroScale;
        putFloat(out, (float) AT(nx, jshort, i) * s);
        putFloat(out + 4, (float) AT(ny, jshort, i) * s);
        putFloat(out + 8, (float) AT(nz, jshort, i) * s);
    }
}

/* Two floats per vertex. */
JNIEXPORT void JNICALL Java_jagex3_graphics2_hw_NativeInterface_copyTexCoords(JNIEnv *env, jobject self, jfloatArray uArray, jfloatArray vArray, jint offset, jint stride, jint count, jlong dest) {
    (void) self;
    uint8_t *out = destination(env, dest, offset, stride, count, 8);
    if (out == NULL || count <= 0) return;
    const Array u = fetch(env, uArray, 0, 4), v = fetch(env, vArray, 1, 4);
    const jfloat *pu = (const jfloat *) u.data, *pv = (const jfloat *) v.data;
    if (u.length >= count && v.length >= count) {
        for (int i = 0; i < count; i++, out += stride) {
            memcpy(out, pu + i, 4);
            memcpy(out + 4, pv + i, 4);
        }
        return;
    }
    for (int i = 0; i < count; i++, out += stride) {
        putFloat(out, i < u.length ? pu[i] : NAN);
        putFloat(out + 4, i < v.length ? pv[i] : NAN);
    }
}

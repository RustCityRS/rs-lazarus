/*
 * Drawing a model.
 *
 * Every vertex is put through the model's matrix and then the camera's, which leaves it in front
 * of the eye, and divided by its distance to land on the buffer. Each face is then filled between
 * the three points its corners landed on.
 *
 * The fill is split the way the toolkit splits it: a triangle is cut into the part above its
 * middle corner and the part below, each part walks its two sides a row at a time, and each row
 * hands a run of pixels to the span fill. Light runs from corner to corner as a whole number with
 * eight places after the point, and the amount it moves by is cut to a whole number before the
 * walk begins, so the light on a face steps rather than slides. Keeping that is the difference
 * between a picture that is nearly right and one that is the same.
 */

#include <math.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#ifdef __wasm_simd128__
#include <wasm_simd128.h>
#endif

#include "sw3d.h"

/** A colour has a blue, a green, a red and an alpha part, in the order they sit in a pixel. */
enum { CHANNELS = 4, ALPHA = 3 };

/** How many pixels of a span the toolkit walks at once. */
enum { GROUP = 4 };

/**
 * The blend mode a texture names when it carries an alpha of its own, rather than leaving how
 * much of a face shows to the face.
 */
enum { SEEN_THROUGH_ITSELF = 2 };

/** The blend mode a texture names when it carries no alpha, and leaves a texel empty instead. */
enum { EMPTY_WHERE_NOT_THERE = 1 };

/**
 * How many textures a face of the ground is blended from, and how many of their shares are
 * carried across it. The last share is what the other two leave over.
 */
enum { BLENDED = 3, MIXED = 2 };

/** A whole share of a texture, which is what a corner carries of its own. */
enum { WHOLE_SHARE = 0xFFFF };

/**
 * The reciprocal a side is divided by.
 *
 * This is the processor's approximation rather than a true division. The light it scales is cut
 * to a whole number straight afterwards, so the approximation decides the answer often enough to
 * matter and has to be the same approximation.
 */
static float reciprocal(float value) {
    return approximateReciprocal(value);
}

#if defined(SW3D_WASM) && defined(__wasm_simd128__)
static float RECIP_INT_1025[1025];
static uint32_t RECIP_MANT_SHL11[4096];

static __attribute__((constructor)) void initRecipIntTable(void) {
    RECIP_INT_1025[0] = approximateReciprocal(LEAST);
    for (int i = 1; i <= 1024; i++) {
        RECIP_INT_1025[i] = approximateReciprocal((float) i);
    }
    for (int i = 0; i < 4096; i++) {
        RECIP_MANT_SHL11[i] = (uint32_t) RECIPROCAL_MANTISSAS_4096[i] << 11;
    }
}

static inline float recipRows(int rows) {
    if (rows <= 0) {
        return RECIP_INT_1025[0];
    }
    if (rows <= 1024) {
        return RECIP_INT_1025[rows];
    }
    return approximateReciprocal((float) rows);
}
#endif


/** Brings a whole number into the range a light step is held in, holding at the ends (x86 CVTTSS2SI + PACKSSDW). */
static int16_t narrow(float value) {
    if (!(value >= -2147483648.0f && value < 2147483648.0f)) {
        return (int16_t) -32768;
    }
    int whole = (int) value;

    if (whole < -32768) {
        return (int16_t) -32768;
    } else if (whole > 32767) {
        return (int16_t) 32767;
    } else {
        return (int16_t) whole;
    }
}

/** Brings a whole number into the range a light is held in, holding at black and at white (x86 CVTTSS2SI). */
static uint16_t hold(float value) {
    if (!(value >= -2147483648.0f && value < 2147483648.0f)) {
        return 0;
    }
    int whole = (int) value;

    if (whole < 0) {
        return 0;
    } else if (whole > 65535) {
        return (uint16_t) 65535;
    } else {
        return (uint16_t) whole;
    }
}

/** A vertex after it has been projected. Behind the eye it has no place on the buffer. */
typedef struct {
    float x;
    float y;
    float depth;

    /** How far from the eye the point ended up, which a texture is read back through. */
    float away;
    int visible;

    /** How far this point has faded towards the water, where one is wholly water. */
    float fade;

    /** Precomputed distance fog factor for this projected vertex. */
    float fogFade;
} Projected;

/**
 * How far a point has faded towards the water, from where it stands in the world.
 *
 * The client counts height downwards, so the height of a thing is the other way round from the
 * place it stands at. A point at the surface has none of the water in it and one as deep as the
 * water reaches has nothing else, and everything between is a straight run from one to the other.
 */
/**
 * Whether everything drawn through water is to be faded almost the whole way whatever its depth,
 * which the client is asked for with SW3D_WATER_RED.
 *
 * Fading by depth only shows what is deep, so what is drawn through water and not deep cannot be
 * told apart from what is not drawn at all. Almost the whole way rather than the whole way,
 * because a face faded the whole way is dropped.
 */
static inline int wateredThroughout(void) {
#ifdef SW3D_WASM
    return 0;
#else
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_WATER_RED") != NULL;
    }

    return listening;
#endif
}

static const float NEARLY_WHOLLY = 0.99f;

/**
 * What a pixel is painted while the client is asked to show where its water is: red for anything
 * drawn in the pass through water, green for a tile the client gave water to.
 *
 * Two colours rather than one, because the whole question is which of the two is on top.
 */
enum { WHOLLY_RED = 0xFF0000, WHOLLY_GREEN = 0x00FF00, WHOLLY_PINK = 0xFF00FF };

#ifdef SW3D_WASM
static int drawingTile;

long wateredTilesDried(void) { return 0; }
long wateredTilesAbove(void) { return 0; }
static inline void underSeen(float under) { (void) under; }
int wateredHundredths(int most) { (void) most; return -1; }
long wateredTilesPainted(void) { return 0; }
void wateredTilesReset(void) {}
#else
/**
 * Whether the face being drawn asked for a texture the toolkit could not hand over, and is being
 * painted so that it cannot be missed.
 */
static int faceBare;

/** Whether the tile being drawn is one the client gave water to and is to be painted red. */
static int tileRedly;

/**
 * Whether the ground being drawn belongs to the pass the eye is out of the water for.
 *
 * The client keeps two grounds and draws one in each pass. Which of them a given patch of the
 * picture came from cannot be told by looking at it, and it decides everything about what the
 * water over it should do, so SW3D_ABOVE_TILES paints whatever the second pass draws.
 */
static int tileAbove;

/**
 * Whether the face being drawn is one the water lets the player see through, painted so that the
 * faces that are and the faces that are not can be told apart in the picture.
 */
static int faceSeenThrough;

/**
 * Whether the tile being drawn is the bed under the water rather than the floor over it, painted
 * so that where the bed reaches can be read off the picture.
 *
 * Water drawn over no bed at all is drawn through to whatever the sky left behind, which comes
 * out far lighter than water over a bed and cannot be told from it by looking at the water.
 */
static int tileBeneath;

/**
 * Whether the face being drawn is one wound away from the eye, which is never drawn at all unless
 * it is being painted to say where such faces lie.
 */
static int faceTurned;

/**
 * How many pixels the filler has laid down, which is what says whether a face counted as drawn
 * reached the picture at all. A face can pass every test put to it and still leave nothing
 * behind, because every pixel of it was further off than what was already there.
 */
static long pixelsLaid;

/**
 * How many pixels the filler has walked, laid down or not. A face that walked none of them never
 * reached the picture at all, and one that walked some and laid none lost every one of them to
 * what was already there.
 */
static long pixelsTried;

/** How many tiles the client gave water to have been drawn. */
static long wateredTiles;

/**
 * How many were handed depths and no water to go with them.
 *
 * The client hands some tiles a depth for every corner and a water colour of nothing, reaching
 * nothing. Those are drawn dry, because there is nothing to carry them towards, and a harbour
 * made of them is drawn in the colour of its own bed.
 */
static long driedTiles;

/**
 * How many tiles carrying water were drawn once the eye was out of it.
 *
 * The client keeps two grounds and both are built from the same heights, so both can carry the
 * water. If the one drawn above the water carries it as well, then whether its water is laid on
 * it is the difference between a surface you can see the bed through and one you cannot.
 */
static long wateredAbove;

long wateredTilesDried(void) {
    return driedTiles;
}

long wateredTilesAbove(void) {
    return wateredAbove;
}

/**
 * How much water the corners of those tiles actually carried, out of the whole.
 *
 * A tile the client gives water to and a tile whose water reaches it are not the same thing, and
 * the difference is invisible from outside: a corner carrying none of it is drawn exactly as a
 * corner with no water over it at all. These say whether the water the client handed over ever
 * reached a pixel.
 */
static float leastUnder = 2.0f;
static float mostUnder = -1.0f;

static void underSeen(float under) {
    if (under < leastUnder) {
        leastUnder = under;
    }
    if (under > mostUnder) {
        mostUnder = under;
    }
}

int wateredHundredths(int most) {
    float found = most ? mostUnder : leastUnder;
    return found < 0.0f || found > 1.0f ? -1 : (int) (found * 100.0f + 0.5f);
}

/** Whether a tile of the ground is being drawn, rather than anything standing on it. */
static int drawingTile;

long wateredTilesPainted(void) {
    return wateredTiles;
}

void wateredTilesReset(void) {
    wateredTiles = 0;
    driedTiles = 0;
    wateredAbove = 0;
    leastUnder = 2.0f;
    mostUnder = -1.0f;
}
#endif

static float fadeAt(const float *place, float x, float y, float z) {
    const Underwater *water = underwater();
    if (!water->under) {
        return 0.0f;
    }

    if (wateredThroughout()) {
        return NEARLY_WHOLLY;
    }

    float height = -(x * place[1] + y * place[5] + z * place[9] + place[13]);
    float fade = (height - water->surface) * water->perDepth;

    if (fade < 0.0f) {
        return 0.0f;
    }

    return fade > 1.0f ? 1.0f : fade;
}

static Projected *projected;
static int projectedRoom;

static int room(void **held, int *have, int want, size_t size) {
    if (*have >= want) {
        return 1;
    }

    void *grown = realloc(*held, (size_t) want * size);
    if (grown == NULL) {
        return 0;
    }

    *held = grown;
    *have = want;
    return 1;
}

/**
 * A corner of a triangle: where it landed, how far away it is, and the light it was given.
 *
 * The light is held as four whole numbers with eight places after the point, one for each part of
 * a pixel, which is the room the walk down a side needs to move a part of a colour by less than a
 * whole step without ever leaving whole numbers.
 */
typedef struct {
    float depth;
    float u;
    float v;
    float w;

    /** The light in this corner before it was cut to a whole number, stepped from the same way. */
    float colourWhole[CHANNELS];

    /**
     * The water and the distance's colour in this corner before they were cut to a whole number.
     *
     * The toolkit starts a side from the cut number, but works out how far the side moves in a
     * row from this one. Stepping from the cut number leaves the step a count short now and then,
     * and a whole row of the face comes out a shade off.
     */
    float waterWhole[CHANNELS];

    float x;
    float y;
    uint16_t colour[CHANNELS];

    /**
     * What the water over the tile puts into this corner, held the way the light is.
     *
     * The colour a corner carries has already had the water's share taken out of it, and this is
     * that share in the water's own colour. The two are carried down the sides and across a row
     * apart from one another and added where a pixel is written, rather than one being carried as
     * an amount and mixed into the other at each pixel. Across a face whose depth changes the two
     * part company, and the faster it changes the further apart they go.
     */
    uint16_t water[CHANNELS];

    /**
     * How much of the first two of the textures a face is blended from this corner carries, out
     * of the whole. What is left over is how much of the third it carries.
     */
    uint16_t mix[MIXED];

    /**
     * How much of the corner the distance took, which the water over a tile is left the rest of.
     *
     * The distance fades what a face comes to, water and all, so what the water puts on a corner
     * is put on before the distance has its say and is left only what the distance did not take.
     * Adding the two as though each had the whole of the corner carries a corner that is both
     * deep and far past a whole colour, and what is written wraps.
     */
    float faded;
} Corner;

/** One side of a triangle, either where it has reached or how far it moves in a row. */
typedef struct {
    float depth;
    float u;
    float v;
    float w;
    int16_t colour[CHANNELS];
    int16_t water[CHANNELS];
    float x;

    /**
     * The shares are carried down a side as floats, not as whole numbers the way the light is,
     * because that is how the toolkit carries them. A step cut to a whole number is up to half a
     * part short on every row, and down a tall face the whole row comes out a shade off.
     */
    float mix[MIXED];
} Side;

/**
 * How much of the distance's own colour a corner this deep has taken on, where one is all of it.
 *
 * The fade runs from the depth it begins at to the far edge of the world, and a corner nearer
 * than it begins has none of it.
 */
static float fadedByDistance(float depth) {
    const Fog *fog = distanceFog();
    float taken = (depth - fog->from) * fog->overRest;

    return taken < 0.0f ? 0.0f : (taken > 1.0f ? 1.0f : taken);
}

typedef struct {
    float from;
    float overRest;
    uint32_t colour;
#ifdef __wasm_simd128__
    v128_t vFog;
    v128_t vWaterTowards;
#endif
} FogCache;

static inline void loadFogCache(FogCache *fc) {
    const Fog *fog = distanceFog();
    fc->from = fog->from;
    fc->overRest = fog->overRest;
    fc->colour = fog->colour;
#ifdef __wasm_simd128__
    uint32_t col = fog->colour;
    fc->vFog = wasm_f32x4_make(
        (float) ((col & 0xFFu) << 8),
        (float) (((col >> 8) & 0xFFu) << 8),
        (float) (((col >> 16) & 0xFFu) << 8),
        (float) (((col >> 24) & 0xFFu) << 8));
    fc->vWaterTowards = wasm_v128_load(underwater()->towards);
#endif
}

static inline float fadedWithCache(float depth, const FogCache *fc) {
    float taken = (depth - fc->from) * fc->overRest;
    return taken < 0.0f ? 0.0f : (taken > 1.0f ? 1.0f : taken);
}

/**
 * One corner of a model's face, lit and then carried towards the water and the distance.
 *
 * The water takes a share of the light and puts its own colour in the place of that share, and
 * the distance does the same with what is left. The toolkit keeps what the corner has left of its
 * own light apart from what the water and the distance put in, and a face that wears nothing adds
 * the two into one colour. A face that wears a texture cannot, because the texture is laid over
 * the light alone, so the two are kept beside each other and added once the pixel is written.
 */
static inline void cornerAtFast(Corner *corner, const Projected *point, uint32_t colour,
                                int alone, const FogCache *fc) {
    corner->mix[0] = 0;
    corner->mix[1] = 0;
    corner->x = point->x;
    corner->y = point->y;
    corner->depth = point->depth;
    corner->u = 0.0f;
    corner->v = 0.0f;
    corner->w = 0.0f;

    float away = point->fogFade;
    float fade = point->fade;
    corner->faded = away;

#ifdef __wasm_simd128__
    v128_t vZero = wasm_f32x4_splat(0.0f);
    v128_t vC16 = wasm_i16x8_shl(
        wasm_u16x8_extend_low_u8x16(wasm_i32x4_splat((int32_t) colour)), 8);
    v128_t vLit = wasm_f32x4_convert_u32x4(wasm_u32x4_extend_low_u16x8(vC16));

    if (away == 0.0f && fade == 0.0f) {
        wasm_v128_store(corner->colour, wasm_i64x2_shuffle(vC16, vZero, 0, 2));
        wasm_v128_store(corner->colourWhole, vLit);
        wasm_v128_store(corner->waterWhole, vZero);
        return;
    }

    v128_t vKeepAway = wasm_f32x4_splat(1.0f - away);
    v128_t vKept, vCarried;
    if (__builtin_expect(fade == 0.0f, 1)) {
        vKept = wasm_f32x4_mul(vLit, vKeepAway);
        vCarried = wasm_f32x4_mul(wasm_f32x4_splat(away), fc->vFog);
    } else {
        v128_t vFade = wasm_f32x4_splat(fade);
        vKept = wasm_f32x4_mul(wasm_f32x4_mul(vLit, wasm_f32x4_splat(1.0f - fade)), vKeepAway);
        vCarried = wasm_f32x4_add(
            wasm_f32x4_mul(wasm_f32x4_mul(vFade, fc->vWaterTowards), vKeepAway),
            wasm_f32x4_mul(wasm_f32x4_splat(away), fc->vFog));
    }

    if (alone) {
        v128_t vSum = wasm_f32x4_add(vKept, vCarried);
        wasm_v128_store(corner->colourWhole, vSum);
        wasm_v128_store(corner->waterWhole, vZero);
        v128_t vSumI = wasm_u32x4_trunc_sat_f32x4(vSum);
        wasm_v128_store(corner->colour, wasm_u16x8_narrow_i32x4(vSumI, vZero));
    } else {
        wasm_v128_store(corner->colourWhole, vKept);
        wasm_v128_store(corner->waterWhole, vCarried);
        v128_t vKeptI = wasm_u32x4_trunc_sat_f32x4(vKept);
        v128_t vCarrI = wasm_u32x4_trunc_sat_f32x4(vCarried);
        wasm_v128_store(corner->colour, wasm_u16x8_narrow_i32x4(vKeptI, vCarrI));
    }
#else
    corner->water[0] = 0;
    corner->water[1] = 0;
    corner->water[2] = 0;
    corner->water[3] = 0;
    for (int part = 0; part < CHANNELS; part++) {
        corner->waterWhole[part] = 0.0f;
    }

    uint16_t c0 = (uint16_t) ((colour & 0xFFu) << 8);
    uint16_t c1 = (uint16_t) (((colour >> 8) & 0xFFu) << 8);
    uint16_t c2 = (uint16_t) (((colour >> 16) & 0xFFu) << 8);
    uint16_t c3 = (uint16_t) (((colour >> 24) & 0xFFu) << 8);
    corner->colour[0] = c0;
    corner->colour[1] = c1;
    corner->colour[2] = c2;
    corner->colour[3] = c3;

    if (away == 0.0f && fade == 0.0f) {
        corner->colourWhole[0] = (float) c0;
        corner->colourWhole[1] = (float) c1;
        corner->colourWhole[2] = (float) c2;
        corner->colourWhole[3] = (float) c3;
    } else {
        uint32_t fogColour = fc->colour;
        const Underwater *water = underwater();

        for (int part = 0; part < CHANNELS; part++) {
            float lit = (float) corner->colour[part];
            float fog = (float) ((fogColour >> (part * 8) & 0xFF) << 8);
            float kept = lit * (1.0f - fade) * (1.0f - away);
            float carried = fade * water->towards[part] * (1.0f - away) + away * fog;

            if (alone) {
                corner->colourWhole[part] = kept + carried;
                corner->waterWhole[part] = 0.0f;
            } else {
                corner->colourWhole[part] = kept;
                corner->waterWhole[part] = carried;
            }
            corner->colour[part] = (uint16_t) corner->colourWhole[part];
            corner->water[part] = (uint16_t) corner->waterWhole[part];
        }
    }
#endif
}

static inline void cornerAt(Corner *corner, const Projected *point, uint32_t colour, int alone) {
    FogCache fc;
    loadFogCache(&fc);
    cornerAtFast(corner, point, colour, alone, &fc);
}

/**
 * Where a corner sits on its texture, kept divided by how far away the corner is.
 */
static inline void onTexture(Corner *corner, float u, float v) {
    corner->u = u * corner->depth;
    corner->v = v * corner->depth;
    corner->w = corner->depth;
}

/** The last texel of a texture each way, and the mask that wraps a coordinate back onto it. */
enum { TEXTURE_EDGE = 127, TEXTURE_WIDE = 128 };

/**
 * Where the three corners of a face sit on the texture it wears.
 *
 * These are what a face wears where the mesh carries no texture space for it: the whole of the
 * texture, laid down the same way round. A face whose texture is placed by a space of its own is
 * given the corners that space worked out instead.
 */
static const float FACE_CORNERS[3][2] = {
    { 0.0f, (float) TEXTURE_EDGE },
    { (float) TEXTURE_EDGE, (float) TEXTURE_EDGE },
    { 0.0f, 0.0f }
};

/**
 * How far a side moves in one row.
 *
 * The rows are counted between the rows the two corners landed on, and the light's part of the
 * answer is cut to a whole number, so a side that climbs by less than one eight-hundredth of a
 * part per row does not climb at all.
 */
static Side sideBetween(const Corner *from, const Corner *to, int rows) {
    float over = reciprocalOfFour(fmaxf((float) rows, LEAST));

    Side side;
    side.x = (to->x - from->x) * over;
    side.depth = (to->depth - from->depth) * over;
    side.u = (to->u - from->u) * over;
    side.v = (to->v - from->v) * over;
    side.w = (to->w - from->w) * over;
    for (int part = 0; part < CHANNELS; part++) {
        side.water[part] = narrow((to->waterWhole[part] - from->waterWhole[part]) * over);
    }

    for (int part = 0; part < CHANNELS; part++) {
        side.colour[part] = narrow((to->colourWhole[part] - from->colourWhole[part]) * over);
    }

    for (int part = 0; part < MIXED; part++) {
        side.mix[part] = ((float) to->mix[part] - (float) from->mix[part]) * over;
    }

    return side;
}

static Side sideAt(const Corner *corner) {
    Side side;
    side.x = corner->x;
    side.depth = corner->depth;
    side.u = corner->u;
    side.v = corner->v;
    side.w = corner->w;
    for (int part = 0; part < CHANNELS; part++) {
        side.water[part] = (int16_t) corner->water[part];
    }

    for (int part = 0; part < CHANNELS; part++) {
        side.colour[part] = (int16_t) corner->colour[part];
    }

    for (int part = 0; part < MIXED; part++) {
        side.mix[part] = (float) corner->mix[part];
    }

    return side;
}

/** Moves a side on by a whole number of rows at once, which is how a clipped side starts. */
static void carry(Side *side, const Side *step, int rows) {
    side->x += (float) rows * step->x;
    side->depth += (float) rows * step->depth;
    side->u += (float) rows * step->u;
    side->v += (float) rows * step->v;
    side->w += (float) rows * step->w;
    for (int part = 0; part < CHANNELS; part++) {
        side->water[part] = (int16_t) (side->water[part] + rows * step->water[part]);
    }

    for (int part = 0; part < CHANNELS; part++) {
        side->colour[part] = (int16_t) (side->colour[part] + (int16_t) rows * step->colour[part]);
    }

    for (int part = 0; part < MIXED; part++) {
        side->mix[part] += (float) rows * step->mix[part];
    }
}

static void advance(Side *side, const Side *step) {
    side->x += step->x;
    side->depth += step->depth;
    side->u += step->u;
    side->v += step->v;
    side->w += step->w;
    for (int part = 0; part < CHANNELS; part++) {
        side->water[part] = (int16_t) (side->water[part] + step->water[part]);
    }

    for (int part = 0; part < CHANNELS; part++) {
        side->colour[part] = (int16_t) (side->colour[part] + step->colour[part]);
    }

    for (int part = 0; part < MIXED; part++) {
        side->mix[part] += step->mix[part];
    }
}

/**
 * Fills one run of pixels between two sides.
 *
 * A pixel is covered when the left and right ends are put on the nearest whole pixel and it falls
 * between them, and it is drawn when nothing already drawn there is nearer. The light moves by a
 * whole number of eight-hundredths per pixel, worked out from the ends before either was brought
 * inside the buffer, so clipping a run does not change the light along the part that is left.
 */
/**
 * Whether how far away a pixel is decides anything.
 *
 * Most of what the toolkit fills is part of the world and is settled a pixel at a time by how far
 * away it is. A thick line is not: it is two triangles laid flat on the picture, and the toolkit
 * fills those without reading or writing a distance at all.
 */
static int distanceDecides = 1;

/**
 * The texture the faces being drawn wear, and how a coordinate that runs off it is brought back.
 *
 * A texture belongs to the face rather than to the span, so it is put here once before a face is
 * filled rather than carried down through every side and every row.
 */
static const uint32_t *texels;

/**
 * The three textures a face of the ground is blended from, where its corners do not all name the
 * same one, or nothing where the face wears a single texture.
 */
static const uint32_t *blended[BLENDED];

/**
 * How much further round its own texture each of the three runs than the face's own place does.
 *
 * A corner names how wide its texture is laid as well as which one it is, and the three may
 * differ, so each is read at the face's place carried that much further.
 */
/**
 * What one place on the tile is multiplied by, and what is then added to it, to reach the place
 * on the texture it wears.
 *
 * The ground lays a tile out on its texture rather than laying a texture on the tile: a tile is
 * counted a whole texture further along for every tile it stands from the near corner of the
 * patch, and the whole of that is brought into the size the tile lays its texture at. A tile
 * laying its texture at a size that divides a tile is moved along a whole number of textures and
 * never shows it, because a texture carries on round itself.
 *
 * Both are worked out for each of the three textures a face can be blended from, and a face
 * wearing one uses the first of them.
 *
 * They are kept apart from where the tile is because the shadow over a tile is read at the place
 * on the tile. The place on the tile is also the smaller number by far, and it is the one that
 * has to survive being carried across a face a pixel at a time.
 */
static float blendedWider[BLENDED];

static float blendedFromAcross[BLENDED];

static float blendedFromDown[BLENDED];

/**
 * Whether where the tile stands is carried whole, as part of the place on the texture.
 *
 * The toolkit does this for one kind of face only: a face wearing one texture, laid at a size
 * other than the tile's, with no shadow over it. It takes where the tile stands into the corner
 * along with the place, multiplies the two by how far away the corner is, and divides that back
 * out a pixel at a time. The division is the rough reciprocal, so the whole widths do not land
 * back where they set off, and that decides the texel at a place near the edge of one. Every
 * other face of the ground carries the place on the tile alone and adds where the tile stands
 * afterwards.
 */
static int tileCarried;

/** How wide one whole texture is counted as being when the ground lays a tile out on one. */
enum { TEXTURE_PER_TILE = 128 };

/**
 * Lays a texture on what is drawn as it stands, which is what a model asks for.
 *
 * A model carries where each corner of a face sits on its texture already, so there is nothing to
 * bring the corners into and nothing to move them along by.
 */
static void layTexturePlain(void) {
    tileCarried = 0;
    for (int which = 0; which < BLENDED; which++) {
        blendedWider[which] = 1.0f;
        blendedFromAcross[which] = 0.0f;
        blendedFromDown[which] = 0.0f;
    }
}

/**
 * Works out what the place on a tile has to be brought to, to reach the place on one of the
 * textures the tile wears.
 *
 * Where the tile stands is kept whole for a face that carries it into its corners, and for every
 * face blended from three textures. A blended face adds it to each texture's place a pixel at a
 * time, the whole widths and all, and a float that large keeps fewer of the place's low bits.
 */
static inline float fmod128f(float v) {
    if (v >= 0.0f && isfinite(v)) {
        if (v < (float) TEXTURE_WIDE) {
            return v;
        }
        return v - floorf(v * (1.0f / (float) TEXTURE_WIDE)) * (float) TEXTURE_WIDE;
    }
    return fmodf(v, (float) TEXTURE_WIDE);
}

static void layTextureAt(int which, int tileSize, int wide, int x, int z, int whole) {
    float laidAt = wide <= 0 || tileSize <= 0 ? 1.0f : (float) tileSize / (float) wide;
    float across = (float) (x * TEXTURE_PER_TILE) * laidAt;
    float down = (float) (z * TEXTURE_PER_TILE) * laidAt;

    blendedWider[which] = laidAt;

    if (whole) {
        blendedFromAcross[which] = across;
        blendedFromDown[which] = down;
    } else {
        /*
         * Only what is left over past a whole texture moves a tile anywhere, because a texture on
         * the ground carries on round itself. Taking the whole ones off keeps the number small,
         * and keeps a tile that is moved a whole number of textures exactly where it was.
         */
        blendedFromAcross[which] = fmod128f(across);
        blendedFromDown[which] = fmod128f(down);
    }
}

static int texelsRepeat;

/**
 * Whether the texture the faces being drawn wear says how much of itself shows, place by place.
 *
 * A texture's blend mode says where the alpha a face is drawn through comes from. Two of the
 * three leave it to the face, and the third puts one in the texture, so a face wearing such a
 * texture is drawn through what is behind it wherever the texture is thin and over it wherever
 * the texture is not. That is what leaves the sky between the leaves of a tree.
 */
static int texelsBlend;

/**
 * Whether the texture the faces being drawn wear says it carries no alpha at all.
 *
 * Such a texture says where it is not there by leaving a texel wholly empty rather than by
 * carrying an alpha, so a face does not cover the pixel it reads one at.
 */
static int texelsSkipEmpty;

/**
 * The picture of the shadow over the tile being drawn, and how far a place on the tile's texture
 * is shifted down to reach a place in it.
 *
 * The ground darkens what it draws by however much of the sun each place is kept out of, and the
 * picture says that place by place. It is read at the same place on the tile the texture is, so a
 * tile is only shaded where it is covered.
 */
static const unsigned char *shadowTexels;

static int shadowTexelShift;


/**
 * How much of the face being drawn shows, out of two hundred and fifty five, or nothing at all
 * when the face is drawn solid.
 *
 * The client hands over an alpha per face and counts it the other way round from how much shows,
 * so a face with no alpha is solid and one with the most is not there at all. Like the texture,
 * it belongs to the face rather than to the span, so it is put here once before the face is
 * filled.
 */
static int faceShows;

/** What a face with no alpha of its own is drawn as. */
enum { WHOLLY_SOLID = 0 };

/** The alpha a face carries when the client wants nothing drawn for it at all. */
enum { WHOLLY_GONE = 0xFF };

/**
 * Where on its texture one pixel of a span reads from.
 *
 * The two coordinates arrive divided by how far away the pixel is, so each is brought back by
 * multiplying by that distance again. The distance is the processor's approximate reciprocal of
 * what the span carries, not a true division, because that is what the toolkit asks for and how
 * close the approximation comes belongs to the instruction set.
 */
/**
 * Brings one coordinate back onto the texture, either by carrying on round it or by holding it at
 * the edge it ran off. Each way round the texture is asked about on its own, because a texture may
 * carry on across and not down.
 */
static int onTheTexture(int at, int carriesOn) {
    if (carriesOn) {
        return at & TEXTURE_EDGE;
    }

    return at < 0 ? 0 : (at > TEXTURE_EDGE ? TEXTURE_EDGE : at);
}

/**
 * How much of the light gets through to one pixel of the tile being drawn, out of the whole.
 */
/**
 * Which place of the picture of a shadow one place on a texture falls in.
 *
 * The toolkit shifts the whole place down as two halves rather than as one number, and then cuts
 * it to a byte twice over, holding it first inside a signed half and then inside an unsigned
 * byte. A place that ran off the near side of the texture comes back out of that at the far end
 * rather than at nought, which is what the shipped toolkit does and is kept.
 */
static int shadowPlace(int at) {
    uint32_t low = ((uint32_t) at & 0xFFFF) >> shadowTexelShift;
    uint32_t high = ((uint32_t) at >> 16) >> shadowTexelShift;
    int32_t both = (int32_t) (high << 16 | low);

    int held = both > 0x7FFF ? 0x7FFF : (both < -0x8000 ? -0x8000 : both);
    return held < 0 ? 0 : (held > 0xFF ? 0xFF : held);
}

static uint32_t shadowAt(float u, float v, float w) {
    float away = reciprocalOfFour(w);
    int across = shadowPlace((int) (u * away));
    int down = shadowPlace((int) (v * away));

    return shadowTexels[down << 8 | across];
}

static uint32_t texelFrom(const uint32_t *from, float u, float v, float w, int which) {
    float away = reciprocalOfFour(w);
    int across = onTheTexture(
        (int) (u * away * blendedWider[which] + blendedFromAcross[which]), texelsRepeat);
    int down = onTheTexture(
        (int) (v * away * blendedWider[which] + blendedFromDown[which]), texelsRepeat);

    return from[(down << 8) | across];
}

static uint32_t texelAt(float u, float v, float w) {
    float away = reciprocalOfFour(w);
    int across;
    int down;

    if (tileCarried) {
        across = (int) (u * away);
        down = (int) (v * away);
    } else {
        across = (int) (u * away * blendedWider[0] + blendedFromAcross[0]);
        down = (int) (v * away * blendedWider[0] + blendedFromDown[0]);
    }

    return texels[(onTheTexture(down, texelsRepeat) << 8) | onTheTexture(across, texelsRepeat)];
}

/**
 * Where the trace this toolkit writes goes, when it was started with SW3D_TRACE naming a file.
 *
 * The trace holds what the rasteriser worked with at every textured pixel, the same things the
 * shipped toolkit's span works with, so that the two can be lined up pixel by pixel and the first
 * value that differs found. The harness writes into the same file between scenes.
 */
#ifdef SW3D_WASM
static inline FILE *traceFile(void) { return NULL; }
static inline void tracePixel(FILE *trace, int x, int y, float w, float u, float v,
                              const uint16_t *light, const uint16_t *water, const uint16_t *mix) {
    (void) trace; (void) x; (void) y; (void) w; (void) u; (void) v;
    (void) light; (void) water; (void) mix;
}
static inline void traceRow(FILE *trace, int x, int y, int count, float depth, float depthStep,
                            const uint16_t *light, const int16_t *lightStep, const uint16_t *water,
                            const int16_t *waterStep) {
    (void) trace; (void) x; (void) y; (void) count; (void) depth; (void) depthStep;
    (void) light; (void) lightStep; (void) water; (void) waterStep;
}
#else
static FILE *traceFile(void) {
    static int opened;
    static FILE *trace;

    if (!opened) {
        const char *named = getenv("SW3D_TRACE");
        trace = named == NULL || named[0] == '\0' ? NULL : fopen(named, "a");
        opened = 1;
    }
    return trace;
}

/**
 * Writes down one textured pixel: where it is, how far away, where on its texture it reads, the
 * light and the water it reached, and the shares of a blended face.
 *
 * Every float is written with nine significant digits, which is enough to read it back as exactly
 * the same float.
 */
static void tracePixel(FILE *trace, int x, int y, float w, float u, float v,
                       const uint16_t *light, const uint16_t *water, const uint16_t *mix) {
    fprintf(trace, "P %d %d %.9g %.9g %.9g %u %u %u %u %u %u %u %u %u %u\n", x, y, (double) w,
        (double) u, (double) v, light[0], light[1], light[2], light[3], water[0], water[1],
        water[2], water[3], mix[0], mix[1]);
    fflush(trace);
}

/**
 * Writes down one run of a row: where it starts, how many pixels it covers, how far away its first
 * pixel is and how far each step moves that, and the light and the water it starts with and steps
 * by. These are what the shipped toolkit hands the routine that walks a run.
 */
static void traceRow(FILE *trace, int x, int y, int count, float depth, float depthStep,
                     const uint16_t *light, const int16_t *lightStep, const uint16_t *water,
                     const int16_t *waterStep) {
    fprintf(trace, "R %d %d %d %.9g %.9g", x, y, count, (double) depth, (double) depthStep);
    for (int part = 0; part < CHANNELS; part++) {
        fprintf(trace, " %u", light[part]);
    }
    for (int part = 0; part < CHANNELS; part++) {
        fprintf(trace, " %d", lightStep[part]);
    }
    for (int part = 0; part < CHANNELS; part++) {
        fprintf(trace, " %u", water[part]);
    }
    for (int part = 0; part < CHANNELS; part++) {
        fprintf(trace, " %d", waterStep[part]);
    }
    fprintf(trace, "\n");
    fflush(trace);
}
#endif

/**
 * One texel of a face blended from three textures.
 *
 * Every one of the three is read at the same place, and the shares the corners carry are what
 * decide how much of each shows. A share is held out of the whole of a short, so the product of a
 * texel and a share keeps its top half.
 */
static void mixedTexel(const uint16_t *share, float u, float v, float w, uint32_t *into) {
    uint32_t held[BLENDED];
    for (int which = 0; which < BLENDED; which++) {
        held[which] = texelFrom(blended[which], u, v, w, which);
    }

    /*
     * What the first two leave over is worked out in the same short they are carried in, so two
     * shares that come to more than the whole between them leave a share that has come round.
     */
    uint16_t rest = (uint16_t) (WHOLE_SHARE - share[0] - share[1]);
    uint32_t shares[BLENDED] = {share[0], share[1], rest};

    for (int part = 0; part < CHANNELS; part++) {
        uint32_t channel = 0;
        for (int which = 0; which < BLENDED; which++) {
            channel += ((held[which] >> (part * 8) & 0xFFu) * shares[which]) >> 16;
        }

        into[part] = channel;
    }
}

/**
 * Fades one part of a pixel towards the water it is seen through.
 *
 * The fade is worked out before the part is cut back down to a byte, in the same eight places
 * after the point the light is carried in, because cutting first and fading afterwards loses the
 * places that decide which way the answer rounds.
 */
/**
 * Puts one pixel of a face over what is already there.
 *
 * A solid face replaces what it covers. One the client gave an alpha to is mixed with it: each
 * side is cut down on its own before they are added, so the answer is up to one lower than
 * cutting the sum once would give, and the part of the face being drawn keeps the places after
 * the point that the walk across the row carries it in.
 *
 * How much the face hides is one less than the whole rather than one more than how much it
 * shows, so a face drawn at its most solid still lets a little of what is behind it through.
 */
/**
 * Puts one pixel of a face over what is already there, through the texture's own alpha.
 *
 * How much of the pixel shows is the alpha the texture kept once the light reached it, and every
 * part of the pixel, the alpha among them, is carried that far from what was already there. Both
 * sides are held in a whole byte rather than in the sixteenth parts the light is carried in,
 * because the texture has already brought the pixel back down to bytes.
 */
static uint32_t seenThrough(uint32_t there, uint32_t mine) {
    uint32_t shows = (mine >> (ALPHA * 8)) & 0xFFu;
    uint32_t hides = 0xFFu - shows;
    uint32_t packed = 0;

    for (int part = 0; part < CHANNELS; part++) {
        uint32_t part0 = ((mine >> (part * 8)) & 0xFFu) * shows;
        uint32_t part1 = ((there >> (part * 8)) & 0xFFu) * hides;
        uint32_t both = (part0 + part1) >> 8;

        packed |= (both > 0xFFu ? 0xFFu : both) << (part * 8);
    }

    return packed;
}

static uint32_t laidOver(uint32_t there, const uint16_t *colour) {
    if (faceShows == WHOLLY_SOLID) {
        uint32_t packed = 0;
        for (int part = 0; part < CHANNELS; part++) {
            packed |= (uint32_t) (colour[part] >> 8) << (part * 8);
        }

        return packed;
    }

    if (drawingTile) {
        uint32_t col = ((uint32_t) (colour[3] >> 8) << 24)
            | ((uint32_t) (colour[2] >> 8) << 16)
            | ((uint32_t) (colour[1] >> 8) << 8)
            | (uint32_t) (colour[0] >> 8);
        uint32_t rb = ((((col & 0xff00ffu) * 155u) >> 8) & 0xff00ffu)
            + ((((there & 0xff00ffu) * 100u) >> 8) & 0xff00ffu);
        uint32_t ag = (((((col >> 8) & 0xff00ffu) * 155u) >> 8) & 0xff00ffu)
            + (((((there >> 8) & 0xff00ffu) * 100u) >> 8) & 0xff00ffu);
        return rb | (ag << 8);
    }

    uint32_t shows = (uint32_t) faceShows;
    uint32_t hides = 0xFFu - shows;
    uint32_t packed = 0;

    for (int part = 0; part < CHANNELS; part++) {
        uint32_t mine = (((uint32_t) (colour[part] >> 8)) * shows) >> 8;
        uint32_t held = (((there >> (part * 8)) & 0xFFu) * hides) >> 8;
        uint32_t both = mine + held;

        packed |= (both > 0xFFu ? 0xFFu : both) << (part * 8);
    }

    return packed;
}

/** The colour of the water over the tile being drawn, or nothing where the tile has none. */
static uint32_t waterOverTile;

/**
 * Carries a pixel of a textured face towards the colour of the water standing over it.
 */

/**
 * The same, for a face with no texture, whose light is kept with eight places after the point.
 */

/**
 * Where one pixel of a group stands on the texture.
 *
 * The toolkit carries the places of a group as two pairs. The first pair is where the group
 * begins and one step on from it, and the second pair is the first moved on by two steps. So the
 * last pixel of a group is one step on and then two, not three steps on, and near an edge of a
 * texel the two sums read different texels.
 */
static float pairedLane(float base, float step, int lane) {
    float pair = lane % 2 == 0 ? base : base + step;
    return lane < 2 ? pair : pair + (step + step);
}

#if defined(SW3D_WASM) && defined(__wasm_simd128__)

static inline int roundSpanEdge(float value) {
    return (int) __builtin_rintf(value);
}

static __attribute__((noinline)) v128_t approximateReciprocal4Slow(v128_t vW) {
    return wasm_f32x4_make(
        approximateReciprocal(wasm_f32x4_extract_lane(vW, 0)),
        approximateReciprocal(wasm_f32x4_extract_lane(vW, 1)),
        approximateReciprocal(wasm_f32x4_extract_lane(vW, 2)),
        approximateReciprocal(wasm_f32x4_extract_lane(vW, 3))
    );
}

static inline v128_t approximateReciprocal4(v128_t vW) {
    v128_t normalPos = wasm_u32x4_lt(
        wasm_i32x4_sub(vW, wasm_i32x4_splat(0x00800000)),
        wasm_i32x4_splat(252 << 23));
    if (__builtin_expect(wasm_i32x4_all_true(normalPos), 1)) {
        v128_t expBits = wasm_v128_and(vW, wasm_i32x4_splat(0x7F800000));
        v128_t idx4 = wasm_v128_and(wasm_u32x4_shr(vW, 11), wasm_i32x4_splat(4095));
        v128_t outExp4 = wasm_i32x4_sub(wasm_i32x4_splat(253 << 23), expBits);
        v128_t mant4 = wasm_i32x4_make(
            (int32_t) RECIP_MANT_SHL11[wasm_i32x4_extract_lane(idx4, 0)],
            (int32_t) RECIP_MANT_SHL11[wasm_i32x4_extract_lane(idx4, 1)],
            (int32_t) RECIP_MANT_SHL11[wasm_i32x4_extract_lane(idx4, 2)],
            (int32_t) RECIP_MANT_SHL11[wasm_i32x4_extract_lane(idx4, 3)]
        );
        return wasm_v128_or(outExp4, mant4);
    }
    return approximateReciprocal4Slow(vW);
}

static inline v128_t narrow4(v128_t v) {
    v128_t vLo = wasm_f32x4_splat(-2147483648.0f);
    v128_t vHi = wasm_f32x4_splat(2147483648.0f);
    v128_t inRange = wasm_v128_and(wasm_f32x4_ge(v, vLo), wasm_f32x4_lt(v, vHi));
    v128_t w = wasm_v128_bitselect(wasm_i32x4_trunc_sat_f32x4(v), wasm_i32x4_splat(-32768), inRange);
    return wasm_i16x8_narrow_i32x4(w, w);
}

static inline void spanSetupVec(const int16_t *leftArr, const int16_t *rightArr,
                                float over, int skipped,
                                v128_t *outCurSplat, v128_t *outStepSplat) {
    v128_t vLeft64 = wasm_v128_load64_splat(leftArr);
    v128_t vFrom = wasm_f32x4_convert_u32x4(wasm_u32x4_extend_low_u16x8(vLeft64));
    v128_t vTo = wasm_f32x4_convert_u32x4(wasm_u32x4_extend_low_u16x8(wasm_v128_load64_splat(rightArr)));
    v128_t vEach = wasm_f32x4_mul(wasm_f32x4_sub(vTo, vFrom), wasm_f32x4_splat(over));

    if (__builtin_expect(skipped == 0, 1)) {
        *outCurSplat = vLeft64;
    } else {
        v128_t vStart = wasm_f32x4_add(vFrom, wasm_f32x4_mul(wasm_f32x4_splat((float) skipped), vEach));
        v128_t vLo = wasm_f32x4_splat(-2147483648.0f);
        v128_t vHi = wasm_f32x4_splat(2147483648.0f);
        v128_t inRangeS = wasm_v128_and(wasm_f32x4_ge(vStart, vLo), wasm_f32x4_lt(vStart, vHi));
        v128_t wS = wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(vStart), inRangeS);
        *outCurSplat = wasm_u16x8_narrow_i32x4(wS, wS);
    }

    v128_t wE = wasm_i32x4_trunc_sat_f32x4(vEach);
    *outStepSplat = wasm_i16x8_narrow_i32x4(wE, wE);
}

static inline void spanSetup4(const int16_t *leftArr, const int16_t *rightArr,
                              float over, float skippedF,
                              uint16_t outVal[CHANNELS], int16_t outStep[CHANNELS]) {
    v128_t vCur, vStep;
    spanSetupVec(leftArr, rightArr, over, (int) skippedF, &vCur, &vStep);
    wasm_v128_store64_lane(outVal, vCur, 0);
    wasm_v128_store64_lane(outStep, vStep, 0);
}

static inline void buildQuad16FromVec(v128_t c0, v128_t s1,
                                      v128_t *out01, v128_t *out23, v128_t *outStep4) {
    v128_t s01 = wasm_v128_and(s1, wasm_i64x2_const(0, -1));
    v128_t c01 = wasm_i16x8_add(c0, s01);
    v128_t s2 = wasm_i16x8_add(s1, s1);
    v128_t c23 = wasm_i16x8_add(c01, s2);
    *out01 = c01;
    *out23 = c23;
    *outStep4 = wasm_i16x8_add(s2, s2);
}

static inline void buildQuad16(const uint16_t cur[CHANNELS], const int16_t step[CHANNELS],
                               v128_t *out01, v128_t *out23, v128_t *outStep4) {
    buildQuad16FromVec(wasm_v128_load64_splat(cur), wasm_v128_load64_splat(step),
                       out01, out23, outStep4);
}

static inline v128_t shadowPlace4(v128_t vAt, int shift) {
    v128_t vLow = wasm_u32x4_shr(wasm_v128_and(vAt, wasm_i32x4_splat(0xFFFF)), (uint32_t) shift);
    v128_t vHigh = wasm_u32x4_shr(wasm_u32x4_shr(vAt, 16), (uint32_t) shift);
    v128_t vBoth = wasm_v128_or(wasm_i32x4_shl(vHigh, 16), vLow);
    return wasm_i32x4_min(wasm_i32x4_max(vBoth, wasm_i32x4_splat(0)), wasm_i32x4_splat(255));
}

static inline v128_t mul8x16hi16(v128_t t, v128_t r) {
    v128_t rLo = wasm_v128_and(r, wasm_i16x8_splat(0x00FF));
    v128_t rHi = wasm_u16x8_shr(r, 8);
    v128_t lo = wasm_u16x8_shr(wasm_i16x8_mul(t, rLo), 8);
    v128_t hi = wasm_i16x8_mul(t, rHi);
    return wasm_u16x8_shr(wasm_i16x8_add(hi, lo), 8);
}

static inline v128_t mul8x16hi8(v128_t s, v128_t c) {
    v128_t cLo = wasm_v128_and(c, wasm_i16x8_splat(0x00FF));
    v128_t cHi = wasm_u16x8_shr(c, 8);
    return wasm_i16x8_add(wasm_i16x8_mul(s, cHi), wasm_u16x8_shr(wasm_i16x8_mul(s, cLo), 8));
}

static inline v128_t shadeTex4(v128_t vTex, v128_t r01, v128_t r23) {
    v128_t t01 = wasm_u16x8_extend_low_u8x16(vTex);
    v128_t t23 = wasm_u16x8_extend_high_u8x16(vTex);
    return wasm_u8x16_narrow_i16x8(mul8x16hi16(t01, r01), mul8x16hi16(t23, r23));
}

static inline void applyShadow4(v128_t c01, v128_t c23,
                                uint32_t s0, uint32_t s1, uint32_t s2, uint32_t s3,
                                v128_t *r01, v128_t *r23) {
    v128_t shAll = wasm_i32x4_make((int32_t) (s0 | (s1 << 16)), (int32_t) (s2 | (s3 << 16)), 0, 0);
    v128_t sh01 = wasm_i16x8_shuffle(shAll, shAll, 0, 0, 0, 0, 1, 1, 1, 1);
    v128_t sh23 = wasm_i16x8_shuffle(shAll, shAll, 2, 2, 2, 2, 3, 3, 3, 3);
    *r01 = mul8x16hi8(sh01, c01);
    *r23 = mul8x16hi8(sh23, c23);
}

static inline v128_t seenThrough4(v128_t vDst, v128_t vMine) {
    v128_t aBytes = wasm_i8x16_shuffle(vMine, vMine, 3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15);
    v128_t invBytes = wasm_i8x16_sub(wasm_i8x16_splat((int8_t) 0xFF), aBytes);
    v128_t m01 = wasm_u16x8_extend_low_u8x16(vMine);
    v128_t m23 = wasm_u16x8_extend_high_u8x16(vMine);
    v128_t d01 = wasm_u16x8_extend_low_u8x16(vDst);
    v128_t d23 = wasm_u16x8_extend_high_u8x16(vDst);
    v128_t a01 = wasm_u16x8_extend_low_u8x16(aBytes);
    v128_t a23 = wasm_u16x8_extend_high_u8x16(aBytes);
    v128_t h01 = wasm_u16x8_extend_low_u8x16(invBytes);
    v128_t h23 = wasm_u16x8_extend_high_u8x16(invBytes);
    v128_t b01 = wasm_u16x8_shr(wasm_i16x8_add(wasm_i16x8_mul(m01, a01), wasm_i16x8_mul(d01, h01)), 8);
    v128_t b23 = wasm_u16x8_shr(wasm_i16x8_add(wasm_i16x8_mul(m23, a23), wasm_i16x8_mul(d23, h23)), 8);
    return wasm_u8x16_narrow_i16x8(b01, b23);
}

static inline v128_t laidOverWaterTile4(v128_t vDst, v128_t vMine) {
    v128_t m01 = wasm_u16x8_extend_low_u8x16(vMine);
    v128_t m23 = wasm_u16x8_extend_high_u8x16(vMine);
    v128_t d01 = wasm_u16x8_extend_low_u8x16(vDst);
    v128_t d23 = wasm_u16x8_extend_high_u8x16(vDst);
    v128_t c155 = wasm_i16x8_splat(155);
    v128_t c100 = wasm_i16x8_splat(100);
    v128_t b01 = wasm_i16x8_add(wasm_u16x8_shr(wasm_i16x8_mul(m01, c155), 8),
                                wasm_u16x8_shr(wasm_i16x8_mul(d01, c100), 8));
    v128_t b23 = wasm_i16x8_add(wasm_u16x8_shr(wasm_i16x8_mul(m23, c155), 8),
                                wasm_u16x8_shr(wasm_i16x8_mul(d23, c100), 8));
    return wasm_u8x16_narrow_i16x8(b01, b23);
}

static inline uint32_t packOpaqueColour(const uint16_t c[CHANNELS]) {
    return (uint32_t) (c[0] >> 8)
        | ((uint32_t) (c[1] >> 8) << 8)
        | ((uint32_t) (c[2] >> 8) << 16)
        | ((uint32_t) (c[3] >> 8) << 24);
}

static inline uint32_t shadeTexScalar(uint32_t texel, const uint16_t reached[CHANNELS]) {
    return (((texel & 0xFFu) * reached[0]) >> 16)
        | (((((texel >> 8) & 0xFFu) * reached[1]) >> 16) << 8)
        | (((((texel >> 16) & 0xFFu) * reached[2]) >> 16) << 16)
        | (((((texel >> 24) & 0xFFu) * reached[3]) >> 16) << 24);
}

static inline uint32_t addWaterSatScalar(uint32_t written, const uint16_t water[CHANNELS]) {
    uint32_t b = (written & 0xFFu) + (water[0] >> 8);
    uint32_t g = ((written >> 8) & 0xFFu) + (water[1] >> 8);
    uint32_t r = ((written >> 16) & 0xFFu) + (water[2] >> 8);
    uint32_t a = ((written >> 24) & 0xFFu) + (water[3] >> 8);
    if (b > 0xFFu) b = 0xFFu;
    if (g > 0xFFu) g = 0xFFu;
    if (r > 0xFFu) r = 0xFFu;
    if (a > 0xFFu) a = 0xFFu;
    return b | (g << 8) | (r << 16) | (a << 24);
}

static inline uint32_t laidOverWaterTileScalar(uint32_t there, uint32_t col) {
    uint32_t rb = ((((col & 0xff00ffu) * 155u) >> 8) & 0xff00ffu)
        + ((((there & 0xff00ffu) * 100u) >> 8) & 0xff00ffu);
    uint32_t ag = (((((col >> 8) & 0xff00ffu) * 155u) >> 8) & 0xff00ffu)
        + (((((there >> 8) & 0xff00ffu) * 100u) >> 8) & 0xff00ffu);
    return rb | (ag << 8);
}

static inline uint32_t texelAtUV(const uint32_t *tex, float uAway, float vAway,
                                 int plain, int repeat,
                                 float wider0, float fromAc0, float fromDn0) {
    int across;
    int down;
    if (plain) {
        across = (int) uAway;
        down = (int) vAway;
    } else {
        across = (int) (uAway * wider0 + fromAc0);
        down = (int) (vAway * wider0 + fromDn0);
    }
    if (repeat) {
        return tex[((down & TEXTURE_EDGE) << 8) | (across & TEXTURE_EDGE)];
    }
    across = across < 0 ? 0 : (across > TEXTURE_EDGE ? TEXTURE_EDGE : across);
    down = down < 0 ? 0 : (down > TEXTURE_EDGE ? TEXTURE_EDGE : down);
    return tex[(down << 8) | across];
}

static inline int clipSpanX(const Side *left, const Side *right, int width,
                            int *outFrom, int *outTo, int *outSkipped, float *outOver) {
    float lx = left->x;
    float rx = right->x;
    if (__builtin_expect(!(lx >= -1000000.0f && lx <= 1000000.0f
                           && rx >= -1000000.0f && rx <= 1000000.0f), 0)) {
        if (!isfinite(lx) || !isfinite(rx)) {
            return 0;
        }
        if (lx < -1000000.0f) lx = -1000000.0f;
        if (lx > 1000000.0f) lx = 1000000.0f;
        if (rx < -1000000.0f) rx = -1000000.0f;
        if (rx > 1000000.0f) rx = 1000000.0f;
    }

    int rawFrom = roundSpanEdge(lx);
    int rawTo = roundSpanEdge(rx);
    int to = rawTo > width ? width : rawTo;
    int skipped = 0;
    int from = rawFrom;
    if (__builtin_expect(from < 0, 0)) {
        skipped = -from;
        from = 0;
    }
    if (to <= from) {
        return 0;
    }
    *outFrom = from;
    *outTo = to;
    *outSkipped = skipped;
    int spanW = rawTo - rawFrom;
    *outOver = (unsigned) spanW <= 1024u ? RECIP_INT_1025[spanW] : reciprocal((float) spanW);
    return 1;
}

static inline void buildSpanDUVWPacked(const Side *left, const Side *right, float over,
                                       float skippedF, float lane0F,
                                       v128_t *outDepth, v128_t *outU, v128_t *outV, v128_t *outW,
                                       v128_t *outStep4) {
    v128_t vLeft = wasm_v128_load(&left->depth);
    v128_t vRight = wasm_v128_load(&right->depth);
    v128_t vStep = wasm_f32x4_mul(wasm_f32x4_sub(vRight, vLeft), wasm_f32x4_splat(over));
    v128_t vBase = wasm_f32x4_sub(
        wasm_f32x4_add(vLeft, wasm_f32x4_mul(wasm_f32x4_splat(skippedF), vStep)),
        wasm_f32x4_mul(wasm_f32x4_splat(lane0F), vStep));

    v128_t lane1V = wasm_f32x4_add(vBase, vStep);
    v128_t vStep2 = wasm_f32x4_add(vStep, vStep);
    v128_t lane2V = wasm_f32x4_add(vBase, vStep2);
    v128_t lane3UV = wasm_f32x4_add(lane1V, vStep2);
    v128_t lane3DW = wasm_f32x4_add(vBase, wasm_f32x4_mul(wasm_f32x4_splat(3.0f), vStep));
    v128_t lane3V = wasm_i32x4_shuffle(lane3DW, lane3UV, 0, 5, 6, 3);

    v128_t t0 = wasm_i32x4_shuffle(vBase, lane1V, 0, 4, 1, 5);
    v128_t t1 = wasm_i32x4_shuffle(lane2V, lane3V, 0, 4, 1, 5);
    v128_t t2 = wasm_i32x4_shuffle(vBase, lane1V, 2, 6, 3, 7);
    v128_t t3 = wasm_i32x4_shuffle(lane2V, lane3V, 2, 6, 3, 7);

    *outDepth = wasm_i32x4_shuffle(t0, t1, 0, 1, 4, 5);
    *outU = wasm_i32x4_shuffle(t0, t1, 2, 3, 6, 7);
    *outV = wasm_i32x4_shuffle(t2, t3, 0, 1, 4, 5);
    *outW = wasm_i32x4_shuffle(t2, t3, 2, 3, 6, 7);
    *outStep4 = wasm_f32x4_mul(wasm_f32x4_splat(4.0f), vStep);
}

static inline __attribute__((always_inline)) void advanceK(
    Side *side, const Side *step,
    int needDepth, int needUV, int needWater, int needMix
) {
    side->x += step->x;
    if (needUV) {
        wasm_v128_store(&side->depth, wasm_f32x4_add(
            wasm_v128_load(&side->depth), wasm_v128_load(&step->depth)));
    } else if (needDepth) {
        side->depth += step->depth;
    }
    if (needWater) {
        wasm_v128_store(side->colour, wasm_i16x8_add(
            wasm_v128_load(side->colour), wasm_v128_load(step->colour)));
    } else {
        wasm_v128_store64_lane(side->colour, wasm_i16x8_add(
            wasm_v128_load64_splat(side->colour), wasm_v128_load64_splat(step->colour)), 0);
    }
    if (needMix) {
        side->mix[0] += step->mix[0];
        side->mix[1] += step->mix[1];
    }
}

static __attribute__((noinline)) void fillSpanGouraudScalar(
    uint32_t *row, float *held, int x, int endX, int lane,
    const float depthLane[GROUP],
    uint16_t colour[CHANNELS], const int16_t colourStep[CHANNELS],
    uint16_t water[CHANNELS], const int16_t waterStep[CHANNELS],
    int hasWater
) {
    for (; x < endX; x++, lane++) {
        float d = depthLane[lane];
        if (d <= held[x]) {
            held[x] = d;
            if (hasWater) {
                uint16_t seen[CHANNELS] = {
                    (uint16_t) (colour[0] + water[0]),
                    (uint16_t) (colour[1] + water[1]),
                    (uint16_t) (colour[2] + water[2]),
                    (uint16_t) (colour[3] + water[3])
                };
                row[x] = packOpaqueColour(seen);
            } else {
                row[x] = packOpaqueColour(colour);
            }
        }
        colour[0] = (uint16_t) (colour[0] + colourStep[0]);
        colour[1] = (uint16_t) (colour[1] + colourStep[1]);
        colour[2] = (uint16_t) (colour[2] + colourStep[2]);
        colour[3] = (uint16_t) (colour[3] + colourStep[3]);
        if (hasWater) {
            water[0] = (uint16_t) (water[0] + waterStep[0]);
            water[1] = (uint16_t) (water[1] + waterStep[1]);
            water[2] = (uint16_t) (water[2] + waterStep[2]);
            water[3] = (uint16_t) (water[3] + waterStep[3]);
        }
    }
}

/* Kernel A1: untextured opaque Gouraud with depth test, optional water. */
static inline __attribute__((always_inline)) void fillSpanGouraudImpl(
    uint32_t *row, float *held, int width, int clipLeft,
    int from, int to, int skipped, float over,
    const Side *left, const Side *right, const int hasWater
) {
    (void) width;
    float skippedF = (float) skipped;
    float depthStep = (right->depth - left->depth) * over;
    int lane0 = (from + clipLeft) & 3;
    float depthBase = left->depth + skippedF * depthStep - (float) lane0 * depthStep;
    v128_t vDepth = wasm_f32x4_make(
        depthBase,
        depthBase + depthStep,
        depthBase + 2.0f * depthStep,
        depthBase + 3.0f * depthStep
    );
    v128_t vDepthStep4 = wasm_f32x4_splat(4.0f * depthStep);

    v128_t cCur, cStep;
    spanSetupVec(left->colour, right->colour, over, skipped, &cCur, &cStep);
    v128_t wCur = wasm_i32x4_splat(0), wStep = wasm_i32x4_splat(0);
    if (hasWater) {
        spanSetupVec(left->water, right->water, over, skipped, &wCur, &wStep);
    }

    int gx = from - lane0;
    if (lane0 != 0) {
        int headEnd = gx + GROUP;
        if (headEnd > to) headEnd = to;
        float depthLane[GROUP];
        wasm_v128_store(depthLane, vDepth);
        int anyHit = 0;
        for (int hx = from, hl = lane0; hx < headEnd; hx++, hl++) {
            if (depthLane[hl] <= held[hx]) {
                anyHit = 1;
                break;
            }
        }
        if (anyHit) {
            uint16_t colour[CHANNELS];
            int16_t colourStep[CHANNELS];
            wasm_v128_store64_lane(colour, cCur, 0);
            wasm_v128_store64_lane(colourStep, cStep, 0);
            uint16_t water[CHANNELS] = {0, 0, 0, 0};
            int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
            if (hasWater) {
                wasm_v128_store64_lane(water, wCur, 0);
                wasm_v128_store64_lane(waterStep, wStep, 0);
            }
            fillSpanGouraudScalar(row, held, from, headEnd, lane0, depthLane,
                colour, colourStep, water, waterStep, hasWater);
        }
        if (headEnd >= to) {
            return;
        }
        int adv = GROUP - lane0;
        v128_t vAdv16 = wasm_i16x8_splat((int16_t) adv);
        cCur = wasm_i16x8_add(cCur, wasm_i16x8_mul(cStep, vAdv16));
        if (hasWater) {
            wCur = wasm_i16x8_add(wCur, wasm_i16x8_mul(wStep, vAdv16));
        }
        gx += GROUP;
        vDepth = wasm_f32x4_add(vDepth, vDepthStep4);
    }

    if (gx + 4 <= to) {
        v128_t c01, c23, cStep4;
        buildQuad16FromVec(cCur, cStep, &c01, &c23, &cStep4);
        v128_t w01 = wasm_i32x4_splat(0), w23 = wasm_i32x4_splat(0), wStep4 = wasm_i32x4_splat(0);
        if (hasWater) {
            buildQuad16FromVec(wCur, wStep, &w01, &w23, &wStep4);
        }
        do {
            v128_t vHeld = wasm_v128_load(held + gx);
            v128_t mask = wasm_f32x4_le(vDepth, vHeld);
            int bits = wasm_i32x4_bitmask(mask);
            if (bits != 0) {
                v128_t s01 = hasWater ? wasm_i16x8_add(c01, w01) : c01;
                v128_t s23 = hasWater ? wasm_i16x8_add(c23, w23) : c23;
                v128_t packed = wasm_u8x16_narrow_i16x8(wasm_u16x8_shr(s01, 8), wasm_u16x8_shr(s23, 8));
                if (bits == 0xF) {
                    wasm_v128_store(held + gx, vDepth);
                    wasm_v128_store(row + gx, packed);
                } else {
                    wasm_v128_store(held + gx, wasm_v128_bitselect(vDepth, vHeld, mask));
                    v128_t vDst = wasm_v128_load(row + gx);
                    wasm_v128_store(row + gx, wasm_v128_bitselect(packed, vDst, mask));
                }
            }
            vDepth = wasm_f32x4_add(vDepth, vDepthStep4);
            c01 = wasm_i16x8_add(c01, cStep4);
            c23 = wasm_i16x8_add(c23, cStep4);
            if (hasWater) {
                w01 = wasm_i16x8_add(w01, wStep4);
                w23 = wasm_i16x8_add(w23, wStep4);
            }
            gx += 4;
        } while (gx + 4 <= to);
        cCur = c01;
        if (hasWater) {
            wCur = w01;
        }
    }

    if (gx < to) {
        float depthLane[GROUP];
        wasm_v128_store(depthLane, vDepth);
        int anyHit = 0;
        for (int tx = gx, tl = 0; tx < to; tx++, tl++) {
            if (depthLane[tl] <= held[tx]) {
                anyHit = 1;
                break;
            }
        }
        if (anyHit) {
            uint16_t colour[CHANNELS];
            int16_t colourStep[CHANNELS];
            wasm_v128_store64_lane(colour, cCur, 0);
            wasm_v128_store64_lane(colourStep, cStep, 0);
            uint16_t water[CHANNELS] = {0, 0, 0, 0};
            int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
            if (hasWater) {
                wasm_v128_store64_lane(water, wCur, 0);
                wasm_v128_store64_lane(waterStep, wStep, 0);
            }
            fillSpanGouraudScalar(row, held, gx, to, 0, depthLane,
                colour, colourStep, water, waterStep, hasWater);
        }
    }
}

static __attribute__((noinline)) void fillHalfGouraudDepth(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep
) {
    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            fillSpanGouraudImpl(rowPtr, heldPtr, width, clipLeft, from, to, skipped, over, left, right, 0);
        }
        advanceK(left, leftStep, 1, 0, 0, 0);
        advanceK(right, rightStep, 1, 0, 0, 0);
    }
}

static __attribute__((noinline)) void fillHalfGouraudWaterDepth(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep
) {
    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            fillSpanGouraudImpl(rowPtr, heldPtr, width, clipLeft, from, to, skipped, over, left, right, 1);
        }
        advanceK(left, leftStep, 1, 0, 1, 0);
        advanceK(right, rightStep, 1, 0, 1, 0);
    }
}

/* Kernel A2: untextured opaque Gouraud without depth test (minimap, thick lines). */
static __attribute__((noinline)) void fillHalfGouraudNoDepth(
    uint32_t *rowPtr, size_t stride, int width, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep
) {
    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            uint16_t colour[CHANNELS];
            int16_t colourStep[CHANNELS];
            spanSetup4(left->colour, right->colour, over, (float) skipped, colour, colourStep);

            int x = from;
            if (x + 4 <= to) {
                v128_t c01, c23, cStep4;
                buildQuad16(colour, colourStep, &c01, &c23, &cStep4);
                do {
                    v128_t packed = wasm_u8x16_narrow_i16x8(wasm_u16x8_shr(c01, 8), wasm_u16x8_shr(c23, 8));
                    wasm_v128_store(rowPtr + x, packed);
                    c01 = wasm_i16x8_add(c01, cStep4);
                    c23 = wasm_i16x8_add(c23, cStep4);
                    x += 4;
                } while (x + 4 <= to);
                wasm_v128_store64_lane(colour, c01, 0);
            }

            for (; x < to; x++) {
                rowPtr[x] = packOpaqueColour(colour);
                colour[0] = (uint16_t) (colour[0] + colourStep[0]);
                colour[1] = (uint16_t) (colour[1] + colourStep[1]);
                colour[2] = (uint16_t) (colour[2] + colourStep[2]);
                colour[3] = (uint16_t) (colour[3] + colourStep[3]);
            }
        }
        advanceK(left, leftStep, 0, 0, 0, 0);
        advanceK(right, rightStep, 0, 0, 0, 0);
    }
}

enum {
    TEX_MODE_OPAQUE = 0,
    TEX_MODE_CUTOUT = 1,
    TEX_MODE_ALPHA = 2,
    TEX_MODE_WATER_TILE = 3
};

static __attribute__((noinline)) void fillSpanTexScalar(
    uint32_t *row, float *held, int x, int endX, int lane,
    const float depthLane[GROUP], const float uLane[GROUP],
    const float vLane[GROUP], const float wLane[GROUP],
    uint16_t colour[CHANNELS], const int16_t colourStep[CHANNELS],
    uint16_t water[CHANNELS], const int16_t waterStep[CHANNELS],
    const uint32_t *tex, const unsigned char *shTex,
    int plain, int repeat, float wider0, float fromAc0, float fromDn0,
    int texMode, int hasShadow, int hasWater
) {
    for (; x < endX; x++, lane++) {
        float d = depthLane[lane];
        if (d <= held[x]) {
            float away = reciprocalOfFour(wLane[lane]);
            float uAway = uLane[lane] * away;
            float vAway = vLane[lane] * away;
            uint32_t texel = texelAtUV(tex, uAway, vAway, plain, repeat, wider0, fromAc0, fromDn0);
            if (texMode != TEX_MODE_CUTOUT || texel != 0u) {
                if (texMode != TEX_MODE_ALPHA) {
                    held[x] = d;
                }
                uint16_t reached[CHANNELS] = { colour[0], colour[1], colour[2], colour[3] };
                if (hasShadow) {
                    uint32_t through = shTex[(shadowPlace((int) vAway) << 8) | shadowPlace((int) uAway)];
                    reached[0] = (uint16_t) ((through * reached[0]) >> 8);
                    reached[1] = (uint16_t) ((through * reached[1]) >> 8);
                    reached[2] = (uint16_t) ((through * reached[2]) >> 8);
                    reached[3] = (uint16_t) ((through * reached[3]) >> 8);
                }
                uint32_t written = shadeTexScalar(texel, reached);
                if (hasWater) {
                    written = addWaterSatScalar(written, water);
                }
                if (texMode == TEX_MODE_ALPHA) {
                    row[x] = seenThrough(row[x], written);
                } else if (texMode == TEX_MODE_WATER_TILE) {
                    row[x] = laidOverWaterTileScalar(row[x], written);
                } else {
                    row[x] = written;
                }
            }
        }
        colour[0] = (uint16_t) (colour[0] + colourStep[0]);
        colour[1] = (uint16_t) (colour[1] + colourStep[1]);
        colour[2] = (uint16_t) (colour[2] + colourStep[2]);
        colour[3] = (uint16_t) (colour[3] + colourStep[3]);
        if (hasWater) {
            water[0] = (uint16_t) (water[0] + waterStep[0]);
            water[1] = (uint16_t) (water[1] + waterStep[1]);
            water[2] = (uint16_t) (water[2] + waterStep[2]);
            water[3] = (uint16_t) (water[3] + waterStep[3]);
        }
    }
}

/* A partial quad at either end of a span contains at most three pixels.
 * Keep the four colour channels and their steps in registers, even though
 * the depth test and texture lookup still run one pixel at a time. */
static inline __attribute__((always_inline)) void fillSpanTexOpaqueScalarRun(
    uint32_t *row, float *held, int x, int endX, int first,
    const float depthLane[GROUP], const float uLane[GROUP],
    const float vLane[GROUP], const float wLane[GROUP],
    v128_t colour, v128_t colourStep, v128_t water, v128_t waterStep,
    const uint32_t *tex, int hasWater
) {
    /* Constant lane indices let LLVM extract from the input vectors directly. */
#pragma clang loop unroll(full)
    for (int lane = 0; lane < GROUP; lane++) {
        if (lane < first || x >= endX) continue;
        float d = depthLane[lane];
        if (d <= held[x]) {
            held[x] = d;
            float away = approximateReciprocal(wLane[lane]);
            int across = ((int) (uLane[lane] * away)) & TEXTURE_EDGE;
            int down = ((int) (vLane[lane] * away)) & TEXTURE_EDGE;
            v128_t t = wasm_v128_load32_splat(tex + ((down << 8) | across));
            v128_t product = wasm_u32x4_extmul_low_u16x8(wasm_u16x8_extend_low_u8x16(t), colour);
            /* The high byte of each 8 by 16 bit product is the shaded channel. */
            v128_t written = wasm_i8x16_shuffle(product, product,
                2, 6, 10, 14, 2, 6, 10, 14, 2, 6, 10, 14, 2, 6, 10, 14);
            if (hasWater) {
                v128_t tint = wasm_u16x8_shr(water, 8);
                written = wasm_u8x16_add_sat(written, wasm_u8x16_narrow_i16x8(tint, tint));
            }
            wasm_v128_store32_lane(row + x, written, 0);
        }
        x++;
        colour = wasm_i16x8_add(colour, colourStep);
        if (hasWater) {
            water = wasm_i16x8_add(water, waterStep);
        }
    }
}

static inline __attribute__((always_inline)) void texScalarRunFast(
    uint32_t *row, float *held, int x, int endX, int lane,
    v128_t vDepth, v128_t vU, v128_t vV, v128_t vW,
    v128_t cCur, v128_t cStep, v128_t wCur, v128_t wStep,
    const uint32_t *tex, const unsigned char *shTex,
    int plain, float wider0, float fromAc0, float fromDn0,
    const int texMode, const int hasShadow, const int hasWater, const int fastUV
) {
    float dLane[GROUP];
    wasm_v128_store(dLane, vDepth);
    float uLane[GROUP], vLane[GROUP], wLane[GROUP];
    if (texMode == TEX_MODE_OPAQUE && !hasShadow && fastUV) {
        wasm_v128_store(uLane, vU);
        wasm_v128_store(vLane, vV);
        wasm_v128_store(wLane, vW);
        fillSpanTexOpaqueScalarRun(row, held, x, endX, lane,
            dLane, uLane, vLane, wLane, cCur, cStep, wCur, wStep, tex, hasWater);
        return;
    }
    int firstHit = x;
    int hitLane = lane;
    while (firstHit < endX && !(dLane[hitLane] <= held[firstHit])) {
        firstHit++;
        hitLane++;
    }
    if (firstHit >= endX) {
        return;
    }

    int skipPix = firstHit - x;
    if (skipPix != 0) {
        v128_t vSkip = wasm_i16x8_splat((int16_t) skipPix);
        cCur = wasm_i16x8_add(cCur, wasm_i16x8_mul(cStep, vSkip));
        if (hasWater) {
            wCur = wasm_i16x8_add(wCur, wasm_i16x8_mul(wStep, vSkip));
        }
    }

    uint16_t colour[CHANNELS];
    int16_t colourStep[CHANNELS];
    wasm_v128_store64_lane(colour, cCur, 0);
    wasm_v128_store64_lane(colourStep, cStep, 0);
    uint16_t water[CHANNELS] = {0, 0, 0, 0};
    int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
    if (hasWater) {
        wasm_v128_store64_lane(water, wCur, 0);
        wasm_v128_store64_lane(waterStep, wStep, 0);
    }

    wasm_v128_store(uLane, vU);
    wasm_v128_store(vLane, vV);
    wasm_v128_store(wLane, vW);

    fillSpanTexScalar(row, held, firstHit, endX, hitLane,
        dLane, uLane, vLane, wLane, colour, colourStep, water, waterStep,
        tex, shTex, fastUV ? 1 : plain, 1, wider0, fromAc0, fromDn0,
        texMode, hasShadow, hasWater);
}

static __attribute__((noinline)) void fillHalfTexSlowUV(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep,
    const uint32_t *tex, const unsigned char *shTex, int shShift,
    int plain, int repeat, float wider0, float fromAc0, float fromDn0,
    int texMode, int hasShadow, int hasWater
) {
    v128_t vMask127 = wasm_i32x4_splat(TEXTURE_EDGE);
    v128_t vZero = wasm_i32x4_splat(0);
    v128_t vWider0 = wasm_f32x4_splat(wider0);
    v128_t vFromAc0 = wasm_f32x4_splat(fromAc0);
    v128_t vFromDn0 = wasm_f32x4_splat(fromDn0);

    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            int lane0 = (from + clipLeft) & 3;
            v128_t vDepth, vU, vV, vW, vStep4;
            buildSpanDUVWPacked(left, right, over, (float) skipped, (float) lane0,
                &vDepth, &vU, &vV, &vW, &vStep4);

            v128_t cCur, cStep;
            spanSetupVec(left->colour, right->colour, over, skipped, &cCur, &cStep);
            v128_t wCur = wasm_i32x4_splat(0), wStep = wasm_i32x4_splat(0);
            if (hasWater) {
                spanSetupVec(left->water, right->water, over, skipped, &wCur, &wStep);
            }

            int gx = from - lane0;
            if (lane0 != 0) {
                int headEnd = gx + GROUP;
                if (headEnd > to) headEnd = to;
                float depthLane[GROUP], uLane[GROUP], vLane[GROUP], wLane[GROUP];
                wasm_v128_store(depthLane, vDepth);
                wasm_v128_store(uLane, vU);
                wasm_v128_store(vLane, vV);
                wasm_v128_store(wLane, vW);
                uint16_t colour[CHANNELS]; int16_t colourStep[CHANNELS];
                wasm_v128_store64_lane(colour, cCur, 0);
                wasm_v128_store64_lane(colourStep, cStep, 0);
                uint16_t water[CHANNELS] = {0, 0, 0, 0}; int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
                if (hasWater) {
                    wasm_v128_store64_lane(water, wCur, 0);
                    wasm_v128_store64_lane(waterStep, wStep, 0);
                }
                fillSpanTexScalar(rowPtr, heldPtr, from, headEnd, lane0, depthLane, uLane, vLane, wLane,
                    colour, colourStep, water, waterStep, tex, shTex,
                    plain, repeat, wider0, fromAc0, fromDn0, texMode, hasShadow, hasWater);
                if (headEnd >= to) {
                    advanceK(left, leftStep, 1, 1, hasWater, 0);
                    advanceK(right, rightStep, 1, 1, hasWater, 0);
                    continue;
                }
                int adv = GROUP - lane0;
                v128_t vAdv16 = wasm_i16x8_splat((int16_t) adv);
                cCur = wasm_i16x8_add(cCur, wasm_i16x8_mul(cStep, vAdv16));
                if (hasWater) {
                    wCur = wasm_i16x8_add(wCur, wasm_i16x8_mul(wStep, vAdv16));
                }
                gx += GROUP;
                vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
            }

            if (gx + 4 <= to) {
                v128_t c01, c23, cStep4;
                buildQuad16FromVec(cCur, cStep, &c01, &c23, &cStep4);
                v128_t w01 = wasm_i32x4_splat(0), w23 = wasm_i32x4_splat(0), wStep4 = wasm_i32x4_splat(0);
                if (hasWater) {
                    buildQuad16FromVec(wCur, wStep, &w01, &w23, &wStep4);
                }
                do {
                    v128_t vHeld = wasm_v128_load(heldPtr + gx);
                    v128_t mask = wasm_f32x4_le(vDepth, vHeld);
                    int bits = wasm_i32x4_bitmask(mask);
                    if (bits != 0) {
                        v128_t vAway = approximateReciprocal4(vW);
                        v128_t vUAway = wasm_f32x4_mul(vU, vAway);
                        v128_t vVAway = wasm_f32x4_mul(vV, vAway);
                        v128_t vAc, vDn;
                        if (plain) {
                            vAc = wasm_i32x4_trunc_sat_f32x4(vUAway);
                            vDn = wasm_i32x4_trunc_sat_f32x4(vVAway);
                        } else {
                            vAc = wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vUAway, vWider0), vFromAc0));
                            vDn = wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vVAway, vWider0), vFromDn0));
                        }
                        if (repeat) {
                            vAc = wasm_v128_and(vAc, vMask127);
                            vDn = wasm_v128_and(vDn, vMask127);
                        } else {
                            vAc = wasm_i32x4_min(wasm_i32x4_max(vAc, vZero), vMask127);
                            vDn = wasm_i32x4_min(wasm_i32x4_max(vDn, vZero), vMask127);
                        }
                        v128_t vIdx = wasm_v128_or(wasm_i32x4_shl(vDn, 8), vAc);
                        v128_t vTex = wasm_i32x4_make(
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 0)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 1)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 2)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 3)]);

                        v128_t writeMask = mask;
                        int wBits = bits;
                        if (texMode == TEX_MODE_CUTOUT) {
                            writeMask = wasm_v128_and(mask, wasm_i32x4_ne(vTex, vZero));
                            wBits = wasm_i32x4_bitmask(writeMask);
                        }
                        if (wBits != 0) {
                            v128_t r01 = c01, r23 = c23;
                            if (hasShadow) {
                                v128_t vShAc = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vUAway), shShift);
                                v128_t vShDn = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vVAway), shShift);
                                v128_t vShIdx = wasm_v128_and(wasm_v128_or(wasm_i32x4_shl(vShDn, 8), vShAc), writeMask);
                                applyShadow4(c01, c23,
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 0)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 1)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 2)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 3)],
                                    &r01, &r23);
                            }
                            v128_t packed = shadeTex4(vTex, r01, r23);
                            if (hasWater) {
                                v128_t wPack = wasm_u8x16_narrow_i16x8(wasm_u16x8_shr(w01, 8), wasm_u16x8_shr(w23, 8));
                                packed = wasm_u8x16_add_sat(packed, wPack);
                            }
                            if (texMode == TEX_MODE_ALPHA) {
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(seenThrough4(vDst, packed), vDst, writeMask));
                            } else if (texMode == TEX_MODE_WATER_TILE) {
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(heldPtr + gx, wasm_v128_bitselect(vDepth, vHeld, writeMask));
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(laidOverWaterTile4(vDst, packed), vDst, writeMask));
                            } else if (wBits == 0xF) {
                                wasm_v128_store(heldPtr + gx, vDepth);
                                wasm_v128_store(rowPtr + gx, packed);
                            } else {
                                wasm_v128_store(heldPtr + gx, wasm_v128_bitselect(vDepth, vHeld, writeMask));
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(packed, vDst, writeMask));
                            }
                        }
                    }
                    vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                    vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                    vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                    vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
                    c01 = wasm_i16x8_add(c01, cStep4);
                    c23 = wasm_i16x8_add(c23, cStep4);
                    if (hasWater) {
                        w01 = wasm_i16x8_add(w01, wStep4);
                        w23 = wasm_i16x8_add(w23, wStep4);
                    }
                    gx += 4;
                } while (gx + 4 <= to);
                cCur = c01;
                if (hasWater) {
                    wCur = w01;
                }
            }

            if (gx < to) {
                float depthLane[GROUP], uLane[GROUP], vLane[GROUP], wLane[GROUP];
                wasm_v128_store(depthLane, vDepth);
                wasm_v128_store(uLane, vU);
                wasm_v128_store(vLane, vV);
                wasm_v128_store(wLane, vW);
                uint16_t colour[CHANNELS]; int16_t colourStep[CHANNELS];
                wasm_v128_store64_lane(colour, cCur, 0);
                wasm_v128_store64_lane(colourStep, cStep, 0);
                uint16_t water[CHANNELS] = {0, 0, 0, 0}; int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
                if (hasWater) {
                    wasm_v128_store64_lane(water, wCur, 0);
                    wasm_v128_store64_lane(waterStep, wStep, 0);
                }
                fillSpanTexScalar(rowPtr, heldPtr, gx, to, 0, depthLane, uLane, vLane, wLane,
                    colour, colourStep, water, waterStep, tex, shTex,
                    plain, repeat, wider0, fromAc0, fromDn0, texMode, hasShadow, hasWater);
            }
        }
        advanceK(left, leftStep, 1, 1, hasWater, 0);
        advanceK(right, rightStep, 1, 1, hasWater, 0);
    }
}

/* Parameterized single-texture half-triangle SIMD128 kernel (fast repeating UV path). */
static inline __attribute__((always_inline)) void fillHalfTexImpl(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep,
    const int texMode, const int hasShadow, const int hasWater
) {
    const uint32_t *tex = texels;
    const unsigned char *shTex = hasShadow ? shadowTexels : NULL;
    int shShift = hasShadow ? shadowTexelShift : 0;
    float wider0 = blendedWider[0];
    float fromAc0 = blendedFromAcross[0];
    float fromDn0 = blendedFromDown[0];
    int plain = tileCarried || (wider0 == 1.0f && fromAc0 == 0.0f && fromDn0 == 0.0f);
    int repeat = texelsRepeat;

    if (__builtin_expect(!repeat || (!hasShadow && !plain), 0)) {
        fillHalfTexSlowUV(rowPtr, heldPtr, stride, width, clipLeft, rows,
            left, right, leftStep, rightStep,
            tex, shTex, shShift, plain, repeat, wider0, fromAc0, fromDn0,
            texMode, hasShadow, hasWater);
        return;
    }

    const int fastUV = !hasShadow;
    v128_t vMask127 = wasm_i32x4_splat(TEXTURE_EDGE);
    v128_t vZero = wasm_i32x4_splat(0);

    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            int lane0 = (from + clipLeft) & 3;
            if (texMode == TEX_MODE_OPAQUE && !hasShadow && to - from == 1) {
                float skippedF = (float) skipped;
                float lane0F = (float) lane0;
                float dStep = (right->depth - left->depth) * over;
                float dBase = left->depth + skippedF * dStep - lane0F * dStep;
                float d = lane0 == 0 ? dBase : dBase + lane0F * dStep;
                if (d <= heldPtr[from]) {
                    heldPtr[from] = d;
                    float uStep = (right->u - left->u) * over;
                    float vStep = (right->v - left->v) * over;
                    float wStep = (right->w - left->w) * over;
                    float uBase = left->u + skippedF * uStep - lane0F * uStep;
                    float vBase = left->v + skippedF * vStep - lane0F * vStep;
                    float wBase = left->w + skippedF * wStep - lane0F * wStep;
                    float u = pairedLane(uBase, uStep, lane0);
                    float v = pairedLane(vBase, vStep, lane0);
                    float w = lane0 == 0 ? wBase : wBase + lane0F * wStep;
                    float away = approximateReciprocal(w);
                    int ac = ((int) (u * away)) & TEXTURE_EDGE;
                    int dn = ((int) (v * away)) & TEXTURE_EDGE;
                    uint32_t texel = tex[(dn << 8) | ac];
                    uint16_t colour[CHANNELS];
                    if (__builtin_expect(skipped == 0, 1)) {
                        colour[0] = (uint16_t) left->colour[0];
                        colour[1] = (uint16_t) left->colour[1];
                        colour[2] = (uint16_t) left->colour[2];
                        colour[3] = (uint16_t) left->colour[3];
                    } else {
                        int16_t unusedStep[CHANNELS];
                        spanSetup4(left->colour, right->colour, over, skippedF, colour, unusedStep);
                    }
                    uint32_t written = shadeTexScalar(texel, colour);
                    if (hasWater) {
                        uint16_t water[CHANNELS];
                        if (__builtin_expect(skipped == 0, 1)) {
                            water[0] = (uint16_t) left->water[0];
                            water[1] = (uint16_t) left->water[1];
                            water[2] = (uint16_t) left->water[2];
                            water[3] = (uint16_t) left->water[3];
                        } else {
                            int16_t unusedWStep[CHANNELS];
                            spanSetup4(left->water, right->water, over, skippedF, water, unusedWStep);
                        }
                        written = addWaterSatScalar(written, water);
                    }
                    rowPtr[from] = written;
                }
                advanceK(left, leftStep, 1, 1, hasWater, 0);
                advanceK(right, rightStep, 1, 1, hasWater, 0);
                continue;
            }

            v128_t vDepth, vU, vV, vW, vStep4;
            buildSpanDUVWPacked(left, right, over, (float) skipped, (float) lane0,
                &vDepth, &vU, &vV, &vW, &vStep4);

            v128_t cCur, cStep;
            spanSetupVec(left->colour, right->colour, over, skipped, &cCur, &cStep);
            v128_t wCur = wasm_i32x4_splat(0), wStep = wasm_i32x4_splat(0);
            if (hasWater) {
                spanSetupVec(left->water, right->water, over, skipped, &wCur, &wStep);
            }

            int gx = from - lane0;
            if (lane0 != 0) {
                int headEnd = gx + GROUP;
                if (headEnd > to) headEnd = to;
                texScalarRunFast(rowPtr, heldPtr, from, headEnd, lane0,
                    vDepth, vU, vV, vW, cCur, cStep, wCur, wStep,
                    tex, shTex, plain, wider0, fromAc0, fromDn0,
                    texMode, hasShadow, hasWater, fastUV);
                if (headEnd >= to) {
                    advanceK(left, leftStep, 1, 1, hasWater, 0);
                    advanceK(right, rightStep, 1, 1, hasWater, 0);
                    continue;
                }
                int adv = GROUP - lane0;
                v128_t vAdv16 = wasm_i16x8_splat((int16_t) adv);
                cCur = wasm_i16x8_add(cCur, wasm_i16x8_mul(cStep, vAdv16));
                if (hasWater) {
                    wCur = wasm_i16x8_add(wCur, wasm_i16x8_mul(wStep, vAdv16));
                }
                gx += GROUP;
                vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
            }

            if (gx + 4 <= to) {
                v128_t c01, c23, cStep4;
                buildQuad16FromVec(cCur, cStep, &c01, &c23, &cStep4);
                v128_t w01 = wasm_i32x4_splat(0), w23 = wasm_i32x4_splat(0), wStep4 = wasm_i32x4_splat(0);
                if (hasWater) {
                    buildQuad16FromVec(wCur, wStep, &w01, &w23, &wStep4);
                }
                do {
                    v128_t vHeld = wasm_v128_load(heldPtr + gx);
                    v128_t mask = wasm_f32x4_le(vDepth, vHeld);
                    int bits = wasm_i32x4_bitmask(mask);
                    if (bits != 0) {
                        v128_t vAway = approximateReciprocal4(vW);
                        v128_t vUAway = wasm_f32x4_mul(vU, vAway);
                        v128_t vVAway = wasm_f32x4_mul(vV, vAway);
                        v128_t vAc, vDn;
                        if (fastUV || plain) {
                            vAc = wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(vUAway), vMask127);
                            vDn = wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(vVAway), vMask127);
                        } else {
                            v128_t vW0 = wasm_f32x4_splat(wider0);
                            vAc = wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(
                                wasm_f32x4_add(wasm_f32x4_mul(vUAway, vW0), wasm_f32x4_splat(fromAc0))), vMask127);
                            vDn = wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(
                                wasm_f32x4_add(wasm_f32x4_mul(vVAway, vW0), wasm_f32x4_splat(fromDn0))), vMask127);
                        }
                        v128_t vIdx = wasm_v128_or(wasm_i32x4_shl(vDn, 8), vAc);
                        v128_t vTex = wasm_i32x4_make(
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 0)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 1)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 2)],
                            (int32_t) tex[wasm_i32x4_extract_lane(vIdx, 3)]);

                        v128_t writeMask = mask;
                        int wBits = bits;
                        if (texMode == TEX_MODE_CUTOUT) {
                            writeMask = wasm_v128_and(mask, wasm_i32x4_ne(vTex, vZero));
                            wBits = wasm_i32x4_bitmask(writeMask);
                        }

                        if (wBits != 0) {
                            v128_t r01 = c01;
                            v128_t r23 = c23;
                            if (hasShadow) {
                                v128_t vShAc = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vUAway), shShift);
                                v128_t vShDn = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vVAway), shShift);
                                v128_t vShIdx = wasm_v128_and(wasm_v128_or(wasm_i32x4_shl(vShDn, 8), vShAc), writeMask);
                                applyShadow4(c01, c23,
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 0)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 1)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 2)],
                                    shTex[wasm_i32x4_extract_lane(vShIdx, 3)],
                                    &r01, &r23);
                            }

                            v128_t packed = shadeTex4(vTex, r01, r23);
                            if (hasWater) {
                                v128_t wPack = wasm_u8x16_narrow_i16x8(wasm_u16x8_shr(w01, 8), wasm_u16x8_shr(w23, 8));
                                packed = wasm_u8x16_add_sat(packed, wPack);
                            }

                            if (texMode == TEX_MODE_ALPHA) {
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(seenThrough4(vDst, packed), vDst, writeMask));
                            } else if (texMode == TEX_MODE_WATER_TILE) {
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(heldPtr + gx, wasm_v128_bitselect(vDepth, vHeld, writeMask));
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(laidOverWaterTile4(vDst, packed), vDst, writeMask));
                            } else if (wBits == 0xF) {
                                wasm_v128_store(heldPtr + gx, vDepth);
                                wasm_v128_store(rowPtr + gx, packed);
                            } else {
                                wasm_v128_store(heldPtr + gx, wasm_v128_bitselect(vDepth, vHeld, writeMask));
                                v128_t vDst = wasm_v128_load(rowPtr + gx);
                                wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(packed, vDst, writeMask));
                            }
                        }
                    }
                    vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                    vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                    vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                    vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
                    c01 = wasm_i16x8_add(c01, cStep4);
                    c23 = wasm_i16x8_add(c23, cStep4);
                    if (hasWater) {
                        w01 = wasm_i16x8_add(w01, wStep4);
                        w23 = wasm_i16x8_add(w23, wStep4);
                    }
                    gx += 4;
                } while (gx + 4 <= to);
                cCur = c01;
                if (hasWater) {
                    wCur = w01;
                }
            }

            if (gx < to) {
                texScalarRunFast(rowPtr, heldPtr, gx, to, 0,
                    vDepth, vU, vV, vW, cCur, cStep, wCur, wStep,
                    tex, shTex, plain, wider0, fromAc0, fromDn0,
                    texMode, hasShadow, hasWater, fastUV);
            }
        }
        advanceK(left, leftStep, 1, 1, hasWater, 0);
        advanceK(right, rightStep, 1, 1, hasWater, 0);
    }
}

static __attribute__((noinline)) void fillHalfTexOpaqueNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_OPAQUE, 0, 0);
}

static __attribute__((noinline)) void fillHalfTexOpaqueWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_OPAQUE, 0, 1);
}

static __attribute__((noinline)) void fillHalfTexShadowNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_OPAQUE, 1, 0);
}

static __attribute__((noinline)) void fillHalfTexShadowWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_OPAQUE, 1, 1);
}

static __attribute__((noinline)) void fillHalfTexCutoutNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_CUTOUT, 0, 0);
}

static __attribute__((noinline)) void fillHalfTexCutoutWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_CUTOUT, 0, 1);
}

static __attribute__((noinline)) void fillHalfTexAlphaNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_ALPHA, 0, 0);
}

static __attribute__((noinline)) void fillHalfTexAlphaWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_ALPHA, 0, 1);
}

static __attribute__((noinline)) void fillHalfTexWaterTileNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    if (shadowTexels != NULL) {
        fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_WATER_TILE, 1, 0);
    } else {
        fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_WATER_TILE, 0, 0);
    }
}

static __attribute__((noinline)) void fillHalfTexWaterTileWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    if (shadowTexels != NULL) {
        fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_WATER_TILE, 1, 1);
    } else {
        fillHalfTexImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, TEX_MODE_WATER_TILE, 0, 1);
    }
}

/* Kernel D: full SIMD128 3-way blended ground (with or without shadow & water). */
static __attribute__((noinline)) v128_t packOverflowQuad(v128_t o0, v128_t o1, v128_t o2, v128_t o3) {
    uint32_t p0 = (uint32_t) wasm_i32x4_extract_lane(o0, 0)
        | ((uint32_t) wasm_i32x4_extract_lane(o0, 1) << 8)
        | ((uint32_t) wasm_i32x4_extract_lane(o0, 2) << 16)
        | ((uint32_t) wasm_i32x4_extract_lane(o0, 3) << 24);
    uint32_t p1 = (uint32_t) wasm_i32x4_extract_lane(o1, 0)
        | ((uint32_t) wasm_i32x4_extract_lane(o1, 1) << 8)
        | ((uint32_t) wasm_i32x4_extract_lane(o1, 2) << 16)
        | ((uint32_t) wasm_i32x4_extract_lane(o1, 3) << 24);
    uint32_t p2 = (uint32_t) wasm_i32x4_extract_lane(o2, 0)
        | ((uint32_t) wasm_i32x4_extract_lane(o2, 1) << 8)
        | ((uint32_t) wasm_i32x4_extract_lane(o2, 2) << 16)
        | ((uint32_t) wasm_i32x4_extract_lane(o2, 3) << 24);
    uint32_t p3 = (uint32_t) wasm_i32x4_extract_lane(o3, 0)
        | ((uint32_t) wasm_i32x4_extract_lane(o3, 1) << 8)
        | ((uint32_t) wasm_i32x4_extract_lane(o3, 2) << 16)
        | ((uint32_t) wasm_i32x4_extract_lane(o3, 3) << 24);
    return wasm_i32x4_make((int32_t) p0, (int32_t) p1, (int32_t) p2, (int32_t) p3);
}

static __attribute__((noinline)) void fillSpanBlendedScalar(
    uint32_t *row, float *held, int x, int endX, int lane,
    const float depthLane[GROUP], const float uLane[GROUP],
    const float vLane[GROUP], const float wLane[GROUP],
    uint16_t colour[CHANNELS], const int16_t colourStep[CHANNELS],
    uint16_t water[CHANNELS], const int16_t waterStep[CHANNELS],
    uint16_t mix[MIXED], const int16_t mixStep[MIXED],
    const uint32_t *b0, const uint32_t *b1, const uint32_t *b2,
    const unsigned char *shTex, int hasShadow, int hasWater
) {
    float bw0 = blendedWider[0], bfa0 = blendedFromAcross[0], bfd0 = blendedFromDown[0];
    float bw1 = blendedWider[1], bfa1 = blendedFromAcross[1], bfd1 = blendedFromDown[1];
    float bw2 = blendedWider[2], bfa2 = blendedFromAcross[2], bfd2 = blendedFromDown[2];

    for (; x < endX; x++, lane++) {
        float d = depthLane[lane];
        if (d <= held[x]) {
            held[x] = d;
            float away = reciprocalOfFour(wLane[lane]);
            float uAway = uLane[lane] * away;
            float vAway = vLane[lane] * away;
            uint32_t h0 = b0[((((int) (vAway * bw0 + bfd0)) & TEXTURE_EDGE) << 8) | (((int) (uAway * bw0 + bfa0)) & TEXTURE_EDGE)];
            uint32_t h1 = b1[((((int) (vAway * bw1 + bfd1)) & TEXTURE_EDGE) << 8) | (((int) (uAway * bw1 + bfa1)) & TEXTURE_EDGE)];
            uint32_t h2 = b2[((((int) (vAway * bw2 + bfd2)) & TEXTURE_EDGE) << 8) | (((int) (uAway * bw2 + bfa2)) & TEXTURE_EDGE)];

            uint32_t m0 = mix[0];
            uint32_t m1 = mix[1];
            uint32_t rest = (uint16_t) (WHOLE_SHARE - m0 - m1);
            uint32_t w0 = (((h0 & 0xFFu) * m0) >> 16) + (((h1 & 0xFFu) * m1) >> 16) + (((h2 & 0xFFu) * rest) >> 16);
            uint32_t w1 = ((((h0 >> 8) & 0xFFu) * m0) >> 16) + ((((h1 >> 8) & 0xFFu) * m1) >> 16) + ((((h2 >> 8) & 0xFFu) * rest) >> 16);
            uint32_t w2 = ((((h0 >> 16) & 0xFFu) * m0) >> 16) + ((((h1 >> 16) & 0xFFu) * m1) >> 16) + ((((h2 >> 16) & 0xFFu) * rest) >> 16);
            uint32_t w3 = ((((h0 >> 24) & 0xFFu) * m0) >> 16) + ((((h1 >> 24) & 0xFFu) * m1) >> 16) + ((((h2 >> 24) & 0xFFu) * rest) >> 16);

            uint16_t r0 = colour[0], r1 = colour[1], r2 = colour[2], r3 = colour[3];
            if (hasShadow) {
                uint32_t through = shTex[(shadowPlace((int) vAway) << 8) | shadowPlace((int) uAway)];
                r0 = (uint16_t) ((through * r0) >> 8);
                r1 = (uint16_t) ((through * r1) >> 8);
                r2 = (uint16_t) ((through * r2) >> 8);
                r3 = (uint16_t) ((through * r3) >> 8);
            }

            uint32_t written = ((w0 * r0) >> 16)
                | (((w1 * r1) >> 16) << 8)
                | (((w2 * r2) >> 16) << 16)
                | (((w3 * r3) >> 16) << 24);
            if (hasWater) {
                written = addWaterSatScalar(written, water);
            }
            row[x] = written;
        }
        colour[0] = (uint16_t) (colour[0] + colourStep[0]);
        colour[1] = (uint16_t) (colour[1] + colourStep[1]);
        colour[2] = (uint16_t) (colour[2] + colourStep[2]);
        colour[3] = (uint16_t) (colour[3] + colourStep[3]);
        if (hasWater) {
            water[0] = (uint16_t) (water[0] + waterStep[0]);
            water[1] = (uint16_t) (water[1] + waterStep[1]);
            water[2] = (uint16_t) (water[2] + waterStep[2]);
            water[3] = (uint16_t) (water[3] + waterStep[3]);
        }
        mix[0] = (uint16_t) (mix[0] + mixStep[0]);
        mix[1] = (uint16_t) (mix[1] + mixStep[1]);
    }
}

static inline __attribute__((always_inline)) void fillHalfBlendedImpl(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep,
    const int hasShadow, const int hasWater
) {
    const uint32_t *b0 = blended[0];
    const uint32_t *b1 = blended[1];
    const uint32_t *b2 = blended[2];
    const unsigned char *shTex = hasShadow ? shadowTexels : NULL;
    int shShift = hasShadow ? shadowTexelShift : 0;

    float bw0 = blendedWider[0], bfa0 = blendedFromAcross[0], bfd0 = blendedFromDown[0];
    float bw1 = blendedWider[1], bfa1 = blendedFromAcross[1], bfd1 = blendedFromDown[1];
    float bw2 = blendedWider[2], bfa2 = blendedFromAcross[2], bfd2 = blendedFromDown[2];

    int sameUV10 = (bw1 == bw0 && bfa1 == bfa0 && bfd1 == bfd0);
    int sameUV20 = (bw2 == bw0 && bfa2 == bfa0 && bfd2 == bfd0);
    int sameUV21 = !sameUV20 && (bw2 == bw1 && bfa2 == bfa1 && bfd2 == bfd1);
    int sameTex10 = sameUV10 && (b1 == b0);
    int sameTex20 = sameUV20 && (b2 == b0);
    int sameTex21 = sameUV21 && (b2 == b1);

    v128_t vMask127 = wasm_i32x4_splat(TEXTURE_EDGE);
    v128_t vFFFF = wasm_i16x8_splat((int16_t) 0xFFFF);
    v128_t vHiMask = wasm_i32x4_splat((int32_t) 0xFFFFFF00u);

    int from, to, skipped;
    float over;
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        if (clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
            int lane0 = (from + clipLeft) & 3;
            float skippedF = (float) skipped;
            v128_t vDepth, vU, vV, vW, vStep4;
            buildSpanDUVWPacked(left, right, over, skippedF, (float) lane0,
                &vDepth, &vU, &vV, &vW, &vStep4);

            v128_t cCur, cStep;
            spanSetupVec(left->colour, right->colour, over, skipped, &cCur, &cStep);
            v128_t wCur = wasm_i32x4_splat(0), wStep = wasm_i32x4_splat(0);
            if (hasWater) {
                spanSetupVec(left->water, right->water, over, skipped, &wCur, &wStep);
            }

            float mEach0 = (right->mix[0] - left->mix[0]) * over;
            float mEach1 = (right->mix[1] - left->mix[1]) * over;
            uint16_t mix[MIXED] = {
                hold(left->mix[0] + skippedF * mEach0),
                hold(left->mix[1] + skippedF * mEach1)
            };
            int16_t mixStep[MIXED] = { narrow(mEach0), narrow(mEach1) };

            int gx = from - lane0;
            if (lane0 != 0) {
                int headEnd = gx + GROUP;
                if (headEnd > to) headEnd = to;
                float depthLane[GROUP];
                wasm_v128_store(depthLane, vDepth);
                int anyHit = 0;
                for (int hx = from, hl = lane0; hx < headEnd; hx++, hl++) {
                    if (depthLane[hl] <= heldPtr[hx]) {
                        anyHit = 1;
                        break;
                    }
                }
                int adv = headEnd - from;
                if (anyHit) {
                    float uLane[GROUP], vLane[GROUP], wLane[GROUP];
                    wasm_v128_store(uLane, vU);
                    wasm_v128_store(vLane, vV);
                    wasm_v128_store(wLane, vW);
                    uint16_t colour[CHANNELS]; int16_t colourStep[CHANNELS];
                    wasm_v128_store64_lane(colour, cCur, 0);
                    wasm_v128_store64_lane(colourStep, cStep, 0);
                    uint16_t water[CHANNELS] = {0, 0, 0, 0}; int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
                    if (hasWater) {
                        wasm_v128_store64_lane(water, wCur, 0);
                        wasm_v128_store64_lane(waterStep, wStep, 0);
                    }
                    fillSpanBlendedScalar(rowPtr, heldPtr, from, headEnd, lane0, depthLane, uLane, vLane, wLane,
                        colour, colourStep, water, waterStep, mix, mixStep,
                        b0, b1, b2, shTex, hasShadow, hasWater);
                } else {
                    mix[0] = (uint16_t) (mix[0] + (uint16_t) (adv * mixStep[0]));
                    mix[1] = (uint16_t) (mix[1] + (uint16_t) (adv * mixStep[1]));
                }
                if (headEnd >= to) {
                    advanceK(left, leftStep, 1, 1, hasWater, 1);
                    advanceK(right, rightStep, 1, 1, hasWater, 1);
                    continue;
                }
                v128_t vAdv16 = wasm_i16x8_splat((int16_t) adv);
                cCur = wasm_i16x8_add(cCur, wasm_i16x8_mul(cStep, vAdv16));
                if (hasWater) {
                    wCur = wasm_i16x8_add(wCur, wasm_i16x8_mul(wStep, vAdv16));
                }
                gx += GROUP;
                vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
            }

            if (gx + 4 <= to) {
                v128_t c01, c23, cStep4;
                buildQuad16FromVec(cCur, cStep, &c01, &c23, &cStep4);
                v128_t w01 = wasm_i32x4_splat(0), w23 = wasm_i32x4_splat(0), wStep4 = wasm_i32x4_splat(0);
                if (hasWater) {
                    buildQuad16FromVec(wCur, wStep, &w01, &w23, &wStep4);
                }

                uint16_t m0_0 = mix[0];
                uint16_t m0_1 = (uint16_t) (m0_0 + mixStep[0]);
                uint16_t m0_2 = (uint16_t) (m0_1 + mixStep[0]);
                uint16_t m0_3 = (uint16_t) (m0_2 + mixStep[0]);
                v128_t m0_01 = wasm_i16x8_make((int16_t) m0_0, (int16_t) m0_0, (int16_t) m0_0, (int16_t) m0_0,
                                               (int16_t) m0_1, (int16_t) m0_1, (int16_t) m0_1, (int16_t) m0_1);
                v128_t m0_23 = wasm_i16x8_make((int16_t) m0_2, (int16_t) m0_2, (int16_t) m0_2, (int16_t) m0_2,
                                               (int16_t) m0_3, (int16_t) m0_3, (int16_t) m0_3, (int16_t) m0_3);
                int16_t m0s4 = (int16_t) (mixStep[0] * 4);

                uint16_t m1_0 = mix[1];
                uint16_t m1_1 = (uint16_t) (m1_0 + mixStep[1]);
                uint16_t m1_2 = (uint16_t) (m1_1 + mixStep[1]);
                uint16_t m1_3 = (uint16_t) (m1_2 + mixStep[1]);
                v128_t m1_01 = wasm_i16x8_make((int16_t) m1_0, (int16_t) m1_0, (int16_t) m1_0, (int16_t) m1_0,
                                               (int16_t) m1_1, (int16_t) m1_1, (int16_t) m1_1, (int16_t) m1_1);
                v128_t m1_23 = wasm_i16x8_make((int16_t) m1_2, (int16_t) m1_2, (int16_t) m1_2, (int16_t) m1_2,
                                               (int16_t) m1_3, (int16_t) m1_3, (int16_t) m1_3, (int16_t) m1_3);
                int16_t m1s4 = (int16_t) (mixStep[1] * 4);

                do {
                    v128_t vHeld = wasm_v128_load(heldPtr + gx);
                    v128_t mask = wasm_f32x4_le(vDepth, vHeld);
                    int bits = wasm_i32x4_bitmask(mask);
                    if (bits != 0) {
                        v128_t vAway = approximateReciprocal4(vW);
                        v128_t vUAway = wasm_f32x4_mul(vU, vAway);
                        v128_t vVAway = wasm_f32x4_mul(vV, vAway);

                        v128_t vBW0 = wasm_f32x4_splat(bw0);
                        v128_t i0 = wasm_v128_or(
                            wasm_i32x4_shl(wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vVAway, vBW0), wasm_f32x4_splat(bfd0))), vMask127), 8),
                            wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vUAway, vBW0), wasm_f32x4_splat(bfa0))), vMask127));
                        int idx0_0 = wasm_i32x4_extract_lane(i0, 0);
                        int idx0_1 = wasm_i32x4_extract_lane(i0, 1);
                        int idx0_2 = wasm_i32x4_extract_lane(i0, 2);
                        int idx0_3 = wasm_i32x4_extract_lane(i0, 3);
                        v128_t vTex0 = wasm_i32x4_make(
                            (int32_t) b0[idx0_0], (int32_t) b0[idx0_1],
                            (int32_t) b0[idx0_2], (int32_t) b0[idx0_3]);

                        v128_t vTex1;
                        int idx1_0 = idx0_0, idx1_1 = idx0_1, idx1_2 = idx0_2, idx1_3 = idx0_3;
                        if (sameTex10) {
                            vTex1 = vTex0;
                        } else {
                            if (!sameUV10) {
                                v128_t vBW1 = wasm_f32x4_splat(bw1);
                                v128_t i1 = wasm_v128_or(
                                    wasm_i32x4_shl(wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vVAway, vBW1), wasm_f32x4_splat(bfd1))), vMask127), 8),
                                    wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vUAway, vBW1), wasm_f32x4_splat(bfa1))), vMask127));
                                idx1_0 = wasm_i32x4_extract_lane(i1, 0);
                                idx1_1 = wasm_i32x4_extract_lane(i1, 1);
                                idx1_2 = wasm_i32x4_extract_lane(i1, 2);
                                idx1_3 = wasm_i32x4_extract_lane(i1, 3);
                            }
                            vTex1 = wasm_i32x4_make(
                                (int32_t) b1[idx1_0], (int32_t) b1[idx1_1],
                                (int32_t) b1[idx1_2], (int32_t) b1[idx1_3]);
                        }

                        v128_t vTex2;
                        if (sameTex20) {
                            vTex2 = vTex0;
                        } else if (sameTex21) {
                            vTex2 = vTex1;
                        } else if (sameUV20) {
                            vTex2 = wasm_i32x4_make(
                                (int32_t) b2[idx0_0], (int32_t) b2[idx0_1],
                                (int32_t) b2[idx0_2], (int32_t) b2[idx0_3]);
                        } else if (sameUV21) {
                            vTex2 = wasm_i32x4_make(
                                (int32_t) b2[idx1_0], (int32_t) b2[idx1_1],
                                (int32_t) b2[idx1_2], (int32_t) b2[idx1_3]);
                        } else {
                            v128_t vBW2 = wasm_f32x4_splat(bw2);
                            v128_t i2 = wasm_v128_or(
                                wasm_i32x4_shl(wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vVAway, vBW2), wasm_f32x4_splat(bfd2))), vMask127), 8),
                                wasm_v128_and(wasm_i32x4_trunc_sat_f32x4(wasm_f32x4_add(wasm_f32x4_mul(vUAway, vBW2), wasm_f32x4_splat(bfa2))), vMask127));
                            vTex2 = wasm_i32x4_make(
                                (int32_t) b2[wasm_i32x4_extract_lane(i2, 0)],
                                (int32_t) b2[wasm_i32x4_extract_lane(i2, 1)],
                                (int32_t) b2[wasm_i32x4_extract_lane(i2, 2)],
                                (int32_t) b2[wasm_i32x4_extract_lane(i2, 3)]);
                        }

                        v128_t rest_01 = wasm_i16x8_sub(wasm_i16x8_sub(vFFFF, m0_01), m1_01);
                        v128_t rest_23 = wasm_i16x8_sub(wasm_i16x8_sub(vFFFF, m0_23), m1_23);

                        v128_t t0_01 = wasm_u16x8_extend_low_u8x16(vTex0);
                        v128_t t0_23 = wasm_u16x8_extend_high_u8x16(vTex0);
                        v128_t t1_01 = wasm_u16x8_extend_low_u8x16(vTex1);
                        v128_t t1_23 = wasm_u16x8_extend_high_u8x16(vTex1);
                        v128_t t2_01 = wasm_u16x8_extend_low_u8x16(vTex2);
                        v128_t t2_23 = wasm_u16x8_extend_high_u8x16(vTex2);

                        v128_t w01Blend = wasm_i16x8_add(
                            wasm_i16x8_add(mul8x16hi16(t0_01, m0_01), mul8x16hi16(t1_01, m1_01)),
                            mul8x16hi16(t2_01, rest_01));
                        v128_t w23Blend = wasm_i16x8_add(
                            wasm_i16x8_add(mul8x16hi16(t0_23, m0_23), mul8x16hi16(t1_23, m1_23)),
                            mul8x16hi16(t2_23, rest_23));

                        v128_t r01 = c01;
                        v128_t r23 = c23;
                        if (hasShadow) {
                            v128_t vShAc = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vUAway), shShift);
                            v128_t vShDn = shadowPlace4(wasm_i32x4_trunc_sat_f32x4(vVAway), shShift);
                            v128_t vShIdx = wasm_v128_and(wasm_v128_or(wasm_i32x4_shl(vShDn, 8), vShAc), mask);
                            applyShadow4(c01, c23,
                                shTex[wasm_i32x4_extract_lane(vShIdx, 0)],
                                shTex[wasm_i32x4_extract_lane(vShIdx, 1)],
                                shTex[wasm_i32x4_extract_lane(vShIdx, 2)],
                                shTex[wasm_i32x4_extract_lane(vShIdx, 3)],
                                &r01, &r23);
                        }

                        v128_t out0 = wasm_u32x4_shr(wasm_u32x4_extmul_low_u16x8(w01Blend, r01), 16);
                        v128_t out1 = wasm_u32x4_shr(wasm_u32x4_extmul_high_u16x8(w01Blend, r01), 16);
                        v128_t out2 = wasm_u32x4_shr(wasm_u32x4_extmul_low_u16x8(w23Blend, r23), 16);
                        v128_t out3 = wasm_u32x4_shr(wasm_u32x4_extmul_high_u16x8(w23Blend, r23), 16);

                        v128_t hiBits = wasm_v128_and(
                            wasm_v128_or(wasm_v128_or(out0, out1), wasm_v128_or(out2, out3)),
                            vHiMask);
                        v128_t packed;
                        if (__builtin_expect(!wasm_v128_any_true(hiBits), 1)) {
                            packed = wasm_u8x16_narrow_i16x8(
                                wasm_u16x8_narrow_i32x4(out0, out1),
                                wasm_u16x8_narrow_i32x4(out2, out3));
                        } else {
                            packed = packOverflowQuad(out0, out1, out2, out3);
                        }

                        if (hasWater) {
                            v128_t wPack = wasm_u8x16_narrow_i16x8(wasm_u16x8_shr(w01, 8), wasm_u16x8_shr(w23, 8));
                            packed = wasm_u8x16_add_sat(packed, wPack);
                        }

                        if (bits == 0xF) {
                            wasm_v128_store(heldPtr + gx, vDepth);
                            wasm_v128_store(rowPtr + gx, packed);
                        } else {
                            wasm_v128_store(heldPtr + gx, wasm_v128_bitselect(vDepth, vHeld, mask));
                            v128_t vDst = wasm_v128_load(rowPtr + gx);
                            wasm_v128_store(rowPtr + gx, wasm_v128_bitselect(packed, vDst, mask));
                        }
                    }
                    vDepth = wasm_f32x4_add(vDepth, wasm_i32x4_shuffle(vStep4, vStep4, 0, 0, 0, 0));
                    vU = wasm_f32x4_add(vU, wasm_i32x4_shuffle(vStep4, vStep4, 1, 1, 1, 1));
                    vV = wasm_f32x4_add(vV, wasm_i32x4_shuffle(vStep4, vStep4, 2, 2, 2, 2));
                    vW = wasm_f32x4_add(vW, wasm_i32x4_shuffle(vStep4, vStep4, 3, 3, 3, 3));
                    c01 = wasm_i16x8_add(c01, cStep4);
                    c23 = wasm_i16x8_add(c23, cStep4);
                    if (hasWater) {
                        w01 = wasm_i16x8_add(w01, wStep4);
                        w23 = wasm_i16x8_add(w23, wStep4);
                    }
                    v128_t m0Step4 = wasm_i16x8_splat(m0s4);
                    v128_t m1Step4 = wasm_i16x8_splat(m1s4);
                    m0_01 = wasm_i16x8_add(m0_01, m0Step4);
                    m0_23 = wasm_i16x8_add(m0_23, m0Step4);
                    m1_01 = wasm_i16x8_add(m1_01, m1Step4);
                    m1_23 = wasm_i16x8_add(m1_23, m1Step4);
                    gx += 4;
                } while (gx + 4 <= to);

                cCur = c01;
                if (hasWater) {
                    wCur = w01;
                }
                mix[0] = (uint16_t) wasm_i16x8_extract_lane(m0_01, 0);
                mix[1] = (uint16_t) wasm_i16x8_extract_lane(m1_01, 0);
            }

            if (gx < to) {
                float depthLane[GROUP];
                wasm_v128_store(depthLane, vDepth);
                int anyHit = 0;
                for (int tx = gx, tl = 0; tx < to; tx++, tl++) {
                    if (depthLane[tl] <= heldPtr[tx]) {
                        anyHit = 1;
                        break;
                    }
                }
                if (anyHit) {
                    float uLane[GROUP], vLane[GROUP], wLane[GROUP];
                    wasm_v128_store(uLane, vU);
                    wasm_v128_store(vLane, vV);
                    wasm_v128_store(wLane, vW);
                    uint16_t colour[CHANNELS]; int16_t colourStep[CHANNELS];
                    wasm_v128_store64_lane(colour, cCur, 0);
                    wasm_v128_store64_lane(colourStep, cStep, 0);
                    uint16_t water[CHANNELS] = {0, 0, 0, 0}; int16_t waterStep[CHANNELS] = {0, 0, 0, 0};
                    if (hasWater) {
                        wasm_v128_store64_lane(water, wCur, 0);
                        wasm_v128_store64_lane(waterStep, wStep, 0);
                    }
                    fillSpanBlendedScalar(rowPtr, heldPtr, gx, to, 0, depthLane, uLane, vLane, wLane,
                        colour, colourStep, water, waterStep, mix, mixStep,
                        b0, b1, b2, shTex, hasShadow, hasWater);
                }
            }
        }
        advanceK(left, leftStep, 1, 1, hasWater, 1);
        advanceK(right, rightStep, 1, 1, hasWater, 1);
    }
}

static __attribute__((noinline)) void fillHalfBlendedNoShadowNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfBlendedImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, 0, 0);
}

static __attribute__((noinline)) void fillHalfBlendedShadowNoWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfBlendedImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, 1, 0);
}

static __attribute__((noinline)) void fillHalfBlendedNoShadowWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfBlendedImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, 0, 1);
}

static __attribute__((noinline)) void fillHalfBlendedShadowWater(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    fillHalfBlendedImpl(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep, 1, 1);
}

/* Kernel E: general fallback for all remaining combinations (translucent models, etc.). */
static void fillSpanGeneral(uint32_t *row, float *held, int width, int clipLeft,
                            const Side *left, const Side *right) {
    int from, to, skipped;
    float over;
    if (!clipSpanX(left, right, width, &from, &to, &skipped, &over)) {
        return;
    }

    float skippedF = (float) skipped;
    float depthStep = (right->depth - left->depth) * over;
    float uStep = (right->u - left->u) * over;
    float vStep = (right->v - left->v) * over;
    float wStep = (right->w - left->w) * over;

    int16_t waterStep[CHANNELS];
    uint16_t water[CHANNELS];
    spanSetup4(left->water, right->water, over, skippedF, water, waterStep);

    uint16_t colour[CHANNELS];
    int16_t colourStep[CHANNELS];
    spanSetup4(left->colour, right->colour, over, skippedF, colour, colourStep);

    int lane0 = (from + clipLeft) & 3;
    int group = from - lane0;
    float lane0F = (float) lane0;
    float depthBase = left->depth + skippedF * depthStep - lane0F * depthStep;
    float uBase = left->u + skippedF * uStep - lane0F * uStep;
    float vBase = left->v + skippedF * vStep - lane0F * vStep;
    float wBase = left->w + skippedF * wStep - lane0F * wStep;

    float uLane[GROUP], vLane[GROUP], wLane[GROUP], depthLane[GROUP];
    for (int lane = 0; lane < GROUP; lane++) {
        uLane[lane] = pairedLane(uBase, uStep, lane);
        vLane[lane] = pairedLane(vBase, vStep, lane);
        wLane[lane] = wBase + (float) lane * wStep;
        depthLane[lane] = depthBase + (float) lane * depthStep;
    }

    uint16_t mix[MIXED];
    int16_t mixStep[MIXED];
    for (int part = 0; part < MIXED; part++) {
        float each = (right->mix[part] - left->mix[part]) * over;
        mix[part] = hold(left->mix[part] + skippedF * each);
        mixStep[part] = narrow(each);
    }

    int writesDepth = distanceDecides && (drawingTile || ((faceShows == WHOLLY_SOLID || texels != NULL) && !texelsBlend));
    int plain = tileCarried || (blendedWider[0] == 1.0f && blendedFromAcross[0] == 0.0f && blendedFromDown[0] == 0.0f);

    for (int x = from; x < to; x++) {
        int lane = x - group;
        float depth = depthLane[lane];

        if (!distanceDecides || depth <= held[x]) {
            float u = uLane[lane];
            float v = vLane[lane];
            float w = wLane[lane];
            uint32_t worn[CHANNELS];
            int covers = 1;
            float away = 0.0f;
            float uAway = 0.0f;
            float vAway = 0.0f;

            if (texels != NULL || shadowTexels != NULL) {
                away = reciprocalOfFour(w);
                uAway = u * away;
                vAway = v * away;
            }

            if (texels != NULL) {
                if (blended[0] == NULL) {
                    uint32_t texel = texelAtUV(texels, uAway, vAway, plain, texelsRepeat,
                                               blendedWider[0], blendedFromAcross[0], blendedFromDown[0]);
                    covers = !texelsSkipEmpty || texel != 0;
                    worn[0] = texel & 0xFFu;
                    worn[1] = (texel >> 8) & 0xFFu;
                    worn[2] = (texel >> 16) & 0xFFu;
                    worn[3] = (texel >> 24) & 0xFFu;
                } else {
                    uint32_t bHeld[BLENDED];
                    for (int which = 0; which < BLENDED; which++) {
                        int ac = onTheTexture((int) (uAway * blendedWider[which] + blendedFromAcross[which]), texelsRepeat);
                        int dn = onTheTexture((int) (vAway * blendedWider[which] + blendedFromDown[which]), texelsRepeat);
                        bHeld[which] = blended[which][(dn << 8) | ac];
                    }
                    uint16_t rest = (uint16_t) (WHOLE_SHARE - mix[0] - mix[1]);
                    uint32_t shares[BLENDED] = {mix[0], mix[1], rest};
                    for (int part = 0; part < CHANNELS; part++) {
                        uint32_t channel = 0;
                        for (int which = 0; which < BLENDED; which++) {
                            channel += ((bHeld[which] >> (part * 8) & 0xFFu) * shares[which]) >> 16;
                        }
                        worn[part] = channel;
                    }
                }
            }

            if (covers) {
                if (writesDepth) {
                    held[x] = depth;
                }

                uint16_t reached[CHANNELS] = { colour[0], colour[1], colour[2], colour[3] };
                if (shadowTexels != NULL) {
                    uint32_t through = shadowTexels[(shadowPlace((int) vAway) << 8) | shadowPlace((int) uAway)];
                    for (int part = 0; part < CHANNELS; part++) {
                        reached[part] = (uint16_t) (through * reached[part] >> 8);
                    }
                }

                if (texels == NULL) {
                    uint16_t seen[CHANNELS] = {
                        (uint16_t) (reached[0] + water[0]),
                        (uint16_t) (reached[1] + water[1]),
                        (uint16_t) (reached[2] + water[2]),
                        (uint16_t) (reached[3] + water[3])
                    };
                    row[x] = laidOver(row[x], seen);
                } else {
                    uint32_t written = 0;
                    for (int part = 0; part < CHANNELS; part++) {
                        written |= (worn[part] * reached[part] >> 16) << (part * 8);
                    }
                    written = addWaterSatScalar(written, water);
                    if (texelsBlend) {
                        row[x] = seenThrough(row[x], written);
                    } else if (faceShows == WHOLLY_SOLID) {
                        row[x] = written;
                    } else if (drawingTile) {
                        row[x] = laidOverWaterTileScalar(row[x], written);
                    } else {
                        uint16_t lifted[CHANNELS] = {
                            (uint16_t) ((written & 0xFFu) << 8),
                            (uint16_t) (((written >> 8) & 0xFFu) << 8),
                            (uint16_t) (((written >> 16) & 0xFFu) << 8),
                            (uint16_t) (((written >> 24) & 0xFFu) << 8)
                        };
                        row[x] = laidOver(row[x], lifted);
                    }
                }
            }
        }

        for (int part = 0; part < CHANNELS; part++) {
            water[part] = (uint16_t) (water[part] + waterStep[part]);
        }
        if (x - group == GROUP - 1) {
            group += GROUP;
            for (int l = 0; l < GROUP; l++) {
                uLane[l] += (float) GROUP * uStep;
                vLane[l] += (float) GROUP * vStep;
                wLane[l] += (float) GROUP * wStep;
                depthLane[l] += (float) GROUP * depthStep;
            }
        }
        for (int part = 0; part < CHANNELS; part++) {
            colour[part] = (uint16_t) (colour[part] + colourStep[part]);
        }
        for (int part = 0; part < MIXED; part++) {
            mix[part] = (uint16_t) (mix[part] + mixStep[part]);
        }
    }
}

enum {
    SPAN_GOURAUD_DEPTH = 0,
    SPAN_GOURAUD_WATER_DEPTH = 1,
    SPAN_GOURAUD_NODEPTH = 2,
    SPAN_TEX_OPAQUE_NOWATER = 3,
    SPAN_TEX_OPAQUE_WATER = 4,
    SPAN_TEX_SHADOW_NOWATER = 5,
    SPAN_TEX_SHADOW_WATER = 6,
    SPAN_TEX_CUTOUT_NOWATER = 7,
    SPAN_TEX_CUTOUT_WATER = 8,
    SPAN_TEX_ALPHA_NOWATER = 9,
    SPAN_TEX_ALPHA_WATER = 10,
    SPAN_TEX_WATER_TILE_NOWATER = 11,
    SPAN_TEX_WATER_TILE_WATER = 12,
    SPAN_TEX_BLENDED_NOSHADOW_NOWATER = 13,
    SPAN_TEX_BLENDED_SHADOW_NOWATER = 14,
    SPAN_TEX_BLENDED_NOSHADOW_WATER = 15,
    SPAN_TEX_BLENDED_SHADOW_WATER = 16,
    SPAN_GENERAL = 17
};

static inline __attribute__((always_inline)) Side sideBetweenK(
    const Corner *from, const Corner *to, int rows,
    int needDepth, int needUV, int needWater, int needMix
) {
    float over = recipRows(rows);
    v128_t vOver = wasm_f32x4_splat(over);
    Side side;
    side.x = (to->x - from->x) * over;
    if (needUV) {
        v128_t vFrom = wasm_v128_load(&from->depth);
        v128_t vTo = wasm_v128_load(&to->depth);
        wasm_v128_store(&side.depth, wasm_f32x4_mul(wasm_f32x4_sub(vTo, vFrom), vOver));
    } else if (needDepth) {
        side.depth = (to->depth - from->depth) * over;
    }
    v128_t vC = wasm_f32x4_mul(
        wasm_f32x4_sub(wasm_v128_load(to->colourWhole), wasm_v128_load(from->colourWhole)),
        vOver);
    wasm_v128_store64_lane(side.colour, narrow4(vC), 0);
    if (needWater) {
        v128_t vW = wasm_f32x4_mul(
            wasm_f32x4_sub(wasm_v128_load(to->waterWhole), wasm_v128_load(from->waterWhole)),
            vOver);
        wasm_v128_store64_lane(side.water, narrow4(vW), 0);
    }
    if (needMix) {
        side.mix[0] = ((float) to->mix[0] - (float) from->mix[0]) * over;
        side.mix[1] = ((float) to->mix[1] - (float) from->mix[1]) * over;
    }
    return side;
}

static inline __attribute__((always_inline)) Side sideAtK(
    const Corner *corner, int needDepth, int needUV, int needWater, int needMix
) {
    Side side;
    side.x = corner->x;
    if (needUV) {
        wasm_v128_store(&side.depth, wasm_v128_load(&corner->depth));
    } else if (needDepth) {
        side.depth = corner->depth;
    }
    if (needWater) {
        wasm_v128_store(side.colour, wasm_v128_load(corner->colour));
    } else {
        wasm_v128_store64_lane(side.colour, wasm_v128_load64_splat(corner->colour), 0);
    }
    if (needMix) {
        side.mix[0] = (float) corner->mix[0];
        side.mix[1] = (float) corner->mix[1];
    }
    return side;
}

static inline __attribute__((always_inline)) void carryK(
    Side *side, const Side *step, int rows,
    int needDepth, int needUV, int needWater, int needMix
) {
    float rowsF = (float) rows;
    side->x += rowsF * step->x;
    if (needUV) {
        wasm_v128_store(&side->depth, wasm_f32x4_add(
            wasm_v128_load(&side->depth),
            wasm_f32x4_mul(wasm_f32x4_splat(rowsF), wasm_v128_load(&step->depth))));
    } else if (needDepth) {
        side->depth += rowsF * step->depth;
    }
    v128_t vRows16 = wasm_i16x8_splat((int16_t) rows);
    if (needWater) {
        wasm_v128_store(side->colour, wasm_i16x8_add(
            wasm_v128_load(side->colour),
            wasm_i16x8_mul(vRows16, wasm_v128_load(step->colour))));
    } else {
        wasm_v128_store64_lane(side->colour, wasm_i16x8_add(
            wasm_v128_load64_splat(side->colour),
            wasm_i16x8_mul(vRows16, wasm_v128_load64_splat(step->colour))), 0);
    }
    if (needMix) {
        side->mix[0] += rowsF * step->mix[0];
        side->mix[1] += rowsF * step->mix[1];
    }
}

static __attribute__((noinline)) void fillHalfGeneral(
    uint32_t *rowPtr, float *heldPtr, size_t stride, int width, int clipLeft, int rows,
    Side *left, Side *right, const Side *leftStep, const Side *rightStep
) {
    for (int done = 0; done < rows; done++, rowPtr += stride, heldPtr += stride) {
        fillSpanGeneral(rowPtr, heldPtr, width, clipLeft, left, right);
        advanceK(left, leftStep, 1, 1, 1, 1);
        advanceK(right, rightStep, 1, 1, 1, 1);
    }
}

static void fillHalfK(int kernel, int row, int rows,
                      Side *left, Side *right, const Side *leftStep, const Side *rightStep) {
    int width = raster.clipRight - raster.clipLeft;
    if (width <= 0) {
        return;
    }
    int clipLeft = raster.clipLeft;
    size_t stride = (size_t) raster.width;
    size_t start = (size_t) (row + raster.clipTop) * stride + (size_t) clipLeft;
    uint32_t *rowPtr = raster.pixels + start;
    float *heldPtr = raster.depths + start;

    switch (kernel) {
        case SPAN_GOURAUD_DEPTH:
            fillHalfGouraudDepth(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_GOURAUD_WATER_DEPTH:
            fillHalfGouraudWaterDepth(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_GOURAUD_NODEPTH:
            fillHalfGouraudNoDepth(rowPtr, stride, width, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_OPAQUE_NOWATER:
            fillHalfTexOpaqueNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_OPAQUE_WATER:
            fillHalfTexOpaqueWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_SHADOW_NOWATER:
            fillHalfTexShadowNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_SHADOW_WATER:
            fillHalfTexShadowWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_CUTOUT_NOWATER:
            fillHalfTexCutoutNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_CUTOUT_WATER:
            fillHalfTexCutoutWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_ALPHA_NOWATER:
            fillHalfTexAlphaNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_ALPHA_WATER:
            fillHalfTexAlphaWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_WATER_TILE_NOWATER:
            fillHalfTexWaterTileNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_WATER_TILE_WATER:
            fillHalfTexWaterTileWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_BLENDED_NOSHADOW_NOWATER:
            fillHalfBlendedNoShadowNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_BLENDED_SHADOW_NOWATER:
            fillHalfBlendedShadowNoWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_BLENDED_NOSHADOW_WATER:
            fillHalfBlendedNoShadowWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        case SPAN_TEX_BLENDED_SHADOW_WATER:
            fillHalfBlendedShadowWater(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
        default:
            fillHalfGeneral(rowPtr, heldPtr, stride, width, clipLeft, rows, left, right, leftStep, rightStep);
            break;
    }
}

long throughWaterFilled(void) { return 0; }
long throughWaterFilledStanding(void) { return 0; }
void throughWaterReset(void) {}

static void fillTriangle(const Corner *a, const Corner *b, const Corner *c) {
    if (raster.pixels == NULL || raster.depths == NULL
        || !isfinite(a->y) || !isfinite(b->y) || !isfinite(c->y)) {
        return;
    }

    int height = raster.clipBottom - raster.clipTop;
    if (height <= 0 || raster.clipRight <= raster.clipLeft) {
        return;
    }

    const Corner *top;
    const Corner *middle;
    const Corner *bottom;

    if (b->y > a->y) {
        if (c->y > b->y) {
            top = a; middle = b; bottom = c;
        } else if (c->y > a->y) {
            top = a; middle = c; bottom = b;
        } else {
            top = c; middle = a; bottom = b;
        }
    } else if (c->y > a->y) {
        top = b; middle = a; bottom = c;
    } else if (c->y > b->y) {
        top = b; middle = c; bottom = a;
    } else {
        top = c; middle = b; bottom = a;
    }

    float ty = top->y < -1000000.0f ? -1000000.0f : (top->y > 1000000.0f ? 1000000.0f : top->y);
    float my = middle->y < -1000000.0f ? -1000000.0f : (middle->y > 1000000.0f ? 1000000.0f : middle->y);
    float by = bottom->y < -1000000.0f ? -1000000.0f : (bottom->y > 1000000.0f ? 1000000.0f : bottom->y);

    int topRow = (int) ty;
    int middleRow = (int) my;
    int bottomRow = (int) by;

    int row = topRow < 0 ? 0 : topRow;
    if (row >= height || bottomRow <= row) {
        return;
    }

    v128_t wwOr = wasm_v128_or(
        wasm_v128_or(wasm_v128_load(a->waterWhole), wasm_v128_load(b->waterWhole)),
        wasm_v128_load(c->waterWhole));
    int hasWater = wasm_v128_any_true(wasm_v128_and(wwOr, wasm_i32x4_splat(0x7FFFFFFF)));
    int hasShadow = shadowTexels != NULL;

    int kernel = SPAN_GENERAL;
    int needDepth = 1;
    int needUV = 1;
    int needWater = 1;
    int needMix = 1;

    if (texels == NULL) {
        if (faceShows == WHOLLY_SOLID && !hasShadow) {
            if (distanceDecides) {
                kernel = hasWater ? SPAN_GOURAUD_WATER_DEPTH : SPAN_GOURAUD_DEPTH;
                needDepth = 1; needUV = 0; needWater = hasWater; needMix = 0;
            } else if (!hasWater) {
                kernel = SPAN_GOURAUD_NODEPTH;
                needDepth = 0; needUV = 0; needWater = 0; needMix = 0;
            }
        }
    } else if (distanceDecides) {
        if (blended[0] == NULL) {
            if (texelsBlend && !texelsSkipEmpty && !hasShadow) {
                kernel = hasWater ? SPAN_TEX_ALPHA_WATER : SPAN_TEX_ALPHA_NOWATER;
                needDepth = 1; needUV = 1; needWater = hasWater; needMix = 0;
            } else if (!texelsBlend) {
                if (faceShows == WHOLLY_SOLID) {
                    if (texelsSkipEmpty && !hasShadow) {
                        kernel = hasWater ? SPAN_TEX_CUTOUT_WATER : SPAN_TEX_CUTOUT_NOWATER;
                        needDepth = 1; needUV = 1; needWater = hasWater; needMix = 0;
                    } else if (!texelsSkipEmpty) {
                        if (hasShadow) {
                            kernel = hasWater ? SPAN_TEX_SHADOW_WATER : SPAN_TEX_SHADOW_NOWATER;
                        } else {
                            kernel = hasWater ? SPAN_TEX_OPAQUE_WATER : SPAN_TEX_OPAQUE_NOWATER;
                        }
                        needDepth = 1; needUV = 1; needWater = hasWater; needMix = 0;
                    }
                } else if (drawingTile && !texelsSkipEmpty) {
                    kernel = hasWater ? SPAN_TEX_WATER_TILE_WATER : SPAN_TEX_WATER_TILE_NOWATER;
                    needDepth = 1; needUV = 1; needWater = hasWater; needMix = 0;
                }
            }
        } else if (!texelsBlend && !texelsSkipEmpty && faceShows == WHOLLY_SOLID && texelsRepeat) {
            if (hasWater) {
                kernel = hasShadow ? SPAN_TEX_BLENDED_SHADOW_WATER : SPAN_TEX_BLENDED_NOSHADOW_WATER;
            } else {
                kernel = hasShadow ? SPAN_TEX_BLENDED_SHADOW_NOWATER : SPAN_TEX_BLENDED_NOSHADOW_NOWATER;
            }
            needDepth = 1; needUV = 1; needWater = hasWater; needMix = 1;
        }
    }

    Side toMiddle = sideBetweenK(top, middle, middleRow - topRow, needDepth, needUV, needWater, needMix);
    Side toBottom = sideBetweenK(top, bottom, bottomRow - topRow, needDepth, needUV, needWater, needMix);

    int skipped = row - topRow;
    int64_t rows64 = (int64_t) middleRow - (int64_t) topRow - (int64_t) skipped;
    if (rows64 > (int64_t) (height - row)) {
        rows64 = (int64_t) (height - row);
    }
    int rows = (int) rows64;

    const Side *leftStepP = toMiddle.x > toBottom.x ? &toBottom : &toMiddle;
    const Side *rightStepP = toMiddle.x > toBottom.x ? &toMiddle : &toBottom;
    Side left = sideAtK(top, needDepth, needUV, needWater, needMix);
    Side right = left;

    if (skipped != 0) {
        carryK(&left, leftStepP, skipped, needDepth, needUV, needWater, needMix);
        carryK(&right, rightStepP, skipped, needDepth, needUV, needWater, needMix);
    }

    if (rows > 0) {
        fillHalfK(kernel, row, rows, &left, &right, leftStepP, rightStepP);
        row += rows;
        skipped = 0;
        rows64 = (int64_t) bottomRow - (int64_t) middleRow;
    } else {
        skipped = -rows;
        rows64 = (int64_t) bottomRow - (int64_t) middleRow + (int64_t) rows;
    }

    if (rows64 > (int64_t) (height - row)) {
        rows64 = (int64_t) (height - row);
    }
    rows = (int) rows64;

    if (rows > 0 && row < height) {
        Side acrossBottom = sideBetweenK(middle, bottom, bottomRow - middleRow, needDepth, needUV, needWater, needMix);
        if (toBottom.x > acrossBottom.x) {
            rightStepP = &acrossBottom;
            right = sideAtK(middle, needDepth, needUV, needWater, needMix);
            if (skipped != 0) {
                carryK(&right, rightStepP, skipped, needDepth, needUV, needWater, needMix);
            }
        } else {
            leftStepP = &acrossBottom;
            left = sideAtK(middle, needDepth, needUV, needWater, needMix);
            if (skipped != 0) {
                carryK(&left, leftStepP, skipped, needDepth, needUV, needWater, needMix);
            }
        }

        fillHalfK(kernel, row, rows, &left, &right, leftStepP, rightStepP);
    }
}

#else

static void fillSpan(int y, const Side *left, const Side *right) {
    if (raster.pixels == NULL || raster.depths == NULL
        || y < 0 || y >= raster.clipBottom - raster.clipTop
        || !isfinite(left->x) || !isfinite(right->x)) {
        return;
    }

    int width = raster.clipRight - raster.clipLeft;
    if (width <= 0) {
        return;
    }

    float lx = left->x;
    float rx = right->x;
    if (lx < -1000000.0f) lx = -1000000.0f;
    if (lx > 1000000.0f) lx = 1000000.0f;
    if (rx < -1000000.0f) rx = -1000000.0f;
    if (rx > 1000000.0f) rx = 1000000.0f;

    int from = (int) lrintf(lx);
    int to = (int) lrintf(rx);
    float over = reciprocal((float) (to - from));

    if (to > width) {
        to = width;
    }

    int skipped = 0;
    if (from < 0) {
        skipped = -from;
        from = 0;
    }

    if (to <= from) {
        return;
    }

    float depthStep = (right->depth - left->depth) * over;

    float uStep = (right->u - left->u) * over;
    float vStep = (right->v - left->v) * over;
    float wStep = (right->w - left->w) * over;

    int16_t waterStep[CHANNELS];
    uint16_t water[CHANNELS];

    for (int part = 0; part < CHANNELS; part++) {
        int to = (uint16_t) right->water[part];
        int from = (uint16_t) left->water[part];

        float each = (float) (to - from) * over;
        waterStep[part] = narrow(each);
        water[part] = hold((float) from + (float) skipped * each);
    }

    int lane0 = (from + raster.clipLeft) & 3;
    int group = from - lane0;
    float depthBase = left->depth + (float) skipped * depthStep
        - (float) lane0 * depthStep;
    float uBase = left->u + (float) skipped * uStep - (float) lane0 * uStep;
    float vBase = left->v + (float) skipped * vStep - (float) lane0 * vStep;
    float wBase = left->w + (float) skipped * wStep - (float) lane0 * wStep;

    float uLane[GROUP];
    float vLane[GROUP];
    float wLane[GROUP];
    float depthLane[GROUP];

    for (int lane = 0; lane < GROUP; lane++) {
        uLane[lane] = pairedLane(uBase, uStep, lane);
        vLane[lane] = pairedLane(vBase, vStep, lane);
        wLane[lane] = wBase + (float) lane * wStep;
        depthLane[lane] = depthBase + (float) lane * depthStep;
    }

    uint16_t colour[CHANNELS];
    int16_t colourStep[CHANNELS];

    for (int part = 0; part < CHANNELS; part++) {
        float each = ((float) (uint16_t) right->colour[part]
                      - (float) (uint16_t) left->colour[part]) * over;
        colour[part] = hold((float) (uint16_t) left->colour[part] + (float) skipped * each);
        colourStep[part] = narrow(each);
    }

    uint16_t mix[MIXED];
    int16_t mixStep[MIXED];

    for (int part = 0; part < MIXED; part++) {
        float each = (right->mix[part] - left->mix[part]) * over;
        mix[part] = hold(left->mix[part] + (float) skipped * each);
        mixStep[part] = narrow(each);
    }

    size_t start = (size_t) (y + raster.clipTop) * (size_t) raster.width
        + (size_t) raster.clipLeft;
    uint32_t *row = raster.pixels + start;
    float *held = raster.depths + start;

    FILE *trace = traceFile();
    if (trace != NULL) {
        traceRow(trace, from + raster.clipLeft, y + raster.clipTop, to - from,
            left->depth + (float) skipped * depthStep, depthStep, colour, colourStep, water,
            waterStep);
    }

    int redly = faceBare || tileRedly || tileAbove || faceSeenThrough || tileBeneath || faceTurned
        || (wateredThroughout() && underwater()->under);
    uint32_t painted = faceTurned ? WHOLLY_GREEN
        : (tileBeneath ? WHOLLY_RED
        : (faceSeenThrough ? WHOLLY_GREEN
        : (tileAbove ? WHOLLY_PINK
        : (faceBare ? WHOLLY_PINK : (tileRedly ? WHOLLY_GREEN : WHOLLY_RED)))));

    for (int x = from; x < to; x++) {
        pixelsTried++;

        int lane = x - group;
        float depth = depthLane[lane];

        if (!distanceDecides || depth <= held[x]) {
            pixelsLaid++;
            float u = uLane[lane];
            float v = vLane[lane];
            float w = wLane[lane];

            uint32_t worn[CHANNELS];
            int covers = 1;

            if (texels != NULL) {
                if (blended[0] == NULL) {
                    uint32_t texel = texelAt(u, v, w);
                    covers = !texelsSkipEmpty || texel != 0;

                    for (int part = 0; part < CHANNELS; part++) {
                        worn[part] = texel >> (part * 8) & 0xFF;
                    }
                } else {
                    mixedTexel(mix, u, v, w, worn);
                }
            }

            if (covers) {
                if (distanceDecides && (drawingTile || ((faceShows == WHOLLY_SOLID || texels != NULL) && !texelsBlend))) {
                    held[x] = depth;
                }

                uint16_t reached[CHANNELS];
                for (int part = 0; part < CHANNELS; part++) {
                    reached[part] = colour[part];
                }

                if (shadowTexels != NULL) {
                    uint32_t through = shadowAt(u, v, w);

                    for (int part = 0; part < CHANNELS; part++) {
                        reached[part] = (uint16_t) (through * reached[part] >> 8);
                    }
                }

                if (redly) {
                    row[x] = painted;
                } else if (texels == NULL) {
                    uint16_t seen[CHANNELS];
                    for (int part = 0; part < CHANNELS; part++) {
                        seen[part] = (uint16_t) (reached[part] + water[part]);
                    }

                    row[x] = laidOver(row[x], seen);
                } else {
                    uint32_t written = 0;
                    for (int part = 0; part < CHANNELS; part++) {
                        written |= (worn[part] * reached[part] >> 16) << (part * 8);
                    }

                    if (trace != NULL) {
                        tracePixel(trace, x + raster.clipLeft, y + raster.clipTop, w, u, v,
                            reached, water, mix);
                    }

                    for (int part = 0; part < CHANNELS; part++) {
                        uint32_t was = (written >> (part * 8)) & 0xFF;
                        uint32_t sum = was + (water[part] >> 8);
                        written = (written & ~(0xFFu << (part * 8)))
                            | ((sum > 0xFF ? 0xFF : sum) << (part * 8));
                    }

                    if (redly) {
                        row[x] = painted;
                    } else if (texelsBlend) {
                        row[x] = seenThrough(row[x], written);
                    } else {
                        uint16_t lifted[CHANNELS] = {
                            (uint16_t) ((written & 0xFF) << 8),
                            (uint16_t) (((written >> 8) & 0xFF) << 8),
                            (uint16_t) (((written >> 16) & 0xFF) << 8),
                            (uint16_t) (((written >> 24) & 0xFF) << 8)
                        };

                        row[x] = laidOver(row[x], lifted);
                    }
                }
            }
        }

        for (int part = 0; part < CHANNELS; part++) {
            water[part] = (uint16_t) (water[part] + waterStep[part]);
        }

        if (x - group == GROUP - 1) {
            group += GROUP;
            for (int lane = 0; lane < GROUP; lane++) {
                uLane[lane] += (float) GROUP * uStep;
                vLane[lane] += (float) GROUP * vStep;
                wLane[lane] += (float) GROUP * wStep;
                depthLane[lane] += (float) GROUP * depthStep;
            }
        }
        for (int part = 0; part < CHANNELS; part++) {
            colour[part] = (uint16_t) (colour[part] + colourStep[part]);
        }

        for (int part = 0; part < MIXED; part++) {
            mix[part] = (uint16_t) (mix[part] + mixStep[part]);
        }
    }
}

static void fillHalf(int row, int rows, Side *left, Side *right, const Side *leftStep,
                     const Side *rightStep) {
    for (int done = 0; done < rows; done++) {
        fillSpan(row + done, left, right);
        advance(left, leftStep);
        advance(right, rightStep);
    }
}

static long filledThroughWater;
static long filledThroughWaterStanding;

long throughWaterFilled(void) {
    return filledThroughWater;
}

long throughWaterFilledStanding(void) {
    return filledThroughWaterStanding;
}

void throughWaterReset(void) {
    filledThroughWater = 0;
    filledThroughWaterStanding = 0;
}

static void fillTriangle(const Corner *a, const Corner *b, const Corner *c) {
    if (raster.pixels == NULL || raster.depths == NULL
        || !isfinite(a->y) || !isfinite(b->y) || !isfinite(c->y)) {
        return;
    }

    int height = raster.clipBottom - raster.clipTop;
    if (height <= 0) {
        return;
    }

    if (underwater()->under) {
        filledThroughWater++;
        if (!drawingTile) {
            filledThroughWaterStanding++;
        }
    }

    const Corner *top;
    const Corner *middle;
    const Corner *bottom;

    if (b->y > a->y) {
        if (c->y > b->y) {
            top = a; middle = b; bottom = c;
        } else if (c->y > a->y) {
            top = a; middle = c; bottom = b;
        } else {
            top = c; middle = a; bottom = b;
        }
    } else if (c->y > a->y) {
        top = b; middle = a; bottom = c;
    } else if (c->y > b->y) {
        top = b; middle = c; bottom = a;
    } else {
        top = c; middle = b; bottom = a;
    }

    float ty = top->y < -1000000.0f ? -1000000.0f : (top->y > 1000000.0f ? 1000000.0f : top->y);
    float my = middle->y < -1000000.0f ? -1000000.0f : (middle->y > 1000000.0f ? 1000000.0f : middle->y);
    float by = bottom->y < -1000000.0f ? -1000000.0f : (bottom->y > 1000000.0f ? 1000000.0f : bottom->y);

    int topRow = (int) ty;
    int middleRow = (int) my;
    int bottomRow = (int) by;

    Side toMiddle = sideBetween(top, middle, middleRow - topRow);
    Side toBottom = sideBetween(top, bottom, bottomRow - topRow);
    Side acrossBottom = sideBetween(middle, bottom, bottomRow - middleRow);

    int row = topRow < 0 ? 0 : topRow;
    if (row >= height) {
        return;
    }
    int skipped = row - topRow;
    int64_t rows64 = (int64_t) middleRow - (int64_t) topRow - (int64_t) skipped;
    if (rows64 > (int64_t) (height - row)) {
        rows64 = (int64_t) (height - row);
    }
    int rows = (int) rows64;

    Side leftStep = toMiddle.x > toBottom.x ? toBottom : toMiddle;
    Side rightStep = toMiddle.x > toBottom.x ? toMiddle : toBottom;
    Side left = sideAt(top);
    Side right = left;

    carry(&left, &leftStep, skipped);
    carry(&right, &rightStep, skipped);

    if (rows > 0) {
        fillHalf(row, rows, &left, &right, &leftStep, &rightStep);
        row += rows;
        skipped = 0;
        rows64 = (int64_t) bottomRow - (int64_t) middleRow;
    } else {
        skipped = -rows;
        rows64 = (int64_t) bottomRow - (int64_t) middleRow + (int64_t) rows;
    }

    if (rows64 > (int64_t) (height - row)) {
        rows64 = (int64_t) (height - row);
    }
    rows = (int) rows64;

    if (rows > 0 && row < height) {
        if (toBottom.x > acrossBottom.x) {
            rightStep = acrossBottom;
            right = sideAt(middle);
            carry(&right, &rightStep, skipped);
        } else {
            leftStep = acrossBottom;
            left = sideAt(middle);
            carry(&left, &leftStep, skipped);
        }

        fillHalf(row, rows, &left, &right, &leftStep, &rightStep);
    }
}
#endif

enum { ROWS = 4 };

/**
 * How many numbers the client reads back about where a model may be clicked: two points and a
 * radius, and a sixth saying whether the rest were written.
 */
enum { CYLINDER_PARTS = 6 };

typedef Sw3dMatrix Transform;

/**
 * The matrix a model is put through once the camera has had it.
 *
 * It opens the picture out to the field the client asked for and leaves the distance from the eye
 * in the fourth place, so that dividing a point by that place is what makes a thing further away
 * smaller. The third place is left running from nothing at the near plane to one at the far
 * plane, which is the range distances are kept in.
 *
 * Folding the field into the matrix is not the same as opening the picture out afterwards. The
 * field then multiplies each term of the sum rather than the sum, and the two answers differ by
 * enough to move the edge of a face onto the next pixel.
 */
static Transform projectionMatrix(void) {
    const Projection *view = projection();
    if (view->hasMatrix) {
        /* 742 Rasterizer_n::SetViewport: the existing spans consume pixel offsets and a [0,1] depth. */
        Transform matrix = view->matrix;
        for (int row = 0; row < ROWS; row++) {
            matrix.row[row][0] *= view->halfWidth;
            matrix.row[row][1] *= view->halfHeight;
            matrix.row[row][2] = (matrix.row[row][2] + matrix.row[row][3]) * 0.5f;
        }
        return matrix;
    }
    float range = view->far - view->near;

    Transform matrix;
    memset(&matrix, 0, sizeof matrix);
    matrix.row[0][0] = view->scaleX;
    matrix.row[1][1] = view->scaleY;
    matrix.row[2][2] = view->far / range;
    matrix.row[2][3] = 1.0f;
    matrix.row[3][2] = -view->near * view->far / range;
    return matrix;
}

/**
 * The picture a model is put through when the client wants it seen from no particular place.
 *
 * Nothing in it carries a distance into the fourth place, so every point comes back with a
 * fourth place of one and nothing shrinks with distance. The picture is that much smaller than
 * the one the eye sees, which is what the client asks for when it is drawing a model into a
 * corner of the screen rather than into the world.
 */
static Transform flatProjection(int smaller) {
    const Projection *view = projection();
    float range = view->far - view->near;
    float shrink = (float) smaller;

    Transform matrix;
    memset(&matrix, 0, sizeof matrix);
    matrix.row[0][0] = view->scaleX / shrink;
    matrix.row[1][1] = view->scaleY / shrink;
    matrix.row[2][2] = 1.0f / range;
    matrix.row[3][2] = -view->near / range;
    matrix.row[3][3] = 1.0f;
    return matrix;
}

/**
 * How the picture is taken, which the client chooses each time it asks for a model to be drawn.
 * Anything below nothing means the eye's own picture.
 */
enum { THROUGH_THE_EYE = -1 };

static Transform pictureOf(int smaller) {
    if (smaller < 0) {
        return projectionMatrix();
    } else {
        return flatProjection(smaller);
    }
}

/**
 * Puts one matrix after another, adding the four terms of a row in pairs.
 *
 * Four numbers added in a different order are a different number as soon as they stop fitting
 * exactly, and this answer decides which pixel the edge of a face lands on, so the pairs are kept.
 */
static Transform after(const float *first, const Transform *second) {
    Transform result;

    for (int row = 0; row < ROWS; row++) {
        const float *terms = first + row * ROWS;

        for (int lane = 0; lane < ROWS; lane++) {
            float even = terms[0] * second->row[0][lane] + terms[2] * second->row[2][lane];
            float odd = terms[1] * second->row[1][lane] + terms[3] * second->row[3][lane];
            result.row[row][lane] = even + odd;
        }
    }

    return result;
}

/**
 * Keeps the sign a distance had before it was divided.
 *
 * Dividing by a distance behind the eye turns the sign of the answer round. The toolkit puts the
 * sign back rather than letting a point behind the eye come out in front of one in front of it.
 */
static float signedAs(float value, float before) {
    return before < 0.0f ? -fabsf(value) : value;
}

/**
 * Puts a point through the sixteen floats of a matrix, leaving all four places as they came out.
 */
static void throughRows(const float *rows, float x, float y, float z, float *into) {
    for (int lane = 0; lane < ROWS; lane++) {
        into[lane] = x * rows[lane] + y * rows[ROWS + lane] + z * rows[2 * ROWS + lane]
            + rows[3 * ROWS + lane];
    }
}

/** 742 Rasterizer_n maps clipped [0,1] depth into the viewport's depth interval. */
static inline float viewportDepth(const Projection *view, float normalized) {
    return view->hasMatrix ? view->minDepth + normalized * (view->maxDepth - view->minDepth) : normalized;
}

/** 742 model::render clips against its matrix's near plane, including for an orthographic view. */
static inline int beforeNear(const Projection *view, float clipZ, float w, int smaller) {
    return view->hasMatrix ? w <= 0.0f || clipZ < 0.0f : smaller < 0 && w < view->near;
}

/** SSE cvttss2si gives INT_MIN for an unrepresentable screen coordinate, including W = 0. */
static jint screenInt(float value) {
    return value >= -2147483648.0f && value < 2147483648.0f ? (jint) value : INT32_MIN;
}

/** 742 model::render tests a vertical capsule against six world-space planes and returns its screen bounds. */
static int visibleMatrixModel(void *model, const void *transform, const Transform *onto,
        const Projection *view, jint *capsule, int *applyFog) {
    int bounds[6];
    modelBounds(model, bounds);
    float radius = (float) modelRadius(model);
    float ends[2][4];
    for (int i = 0; i < 2; i++) {
        matrixTransform(transform, 0.0f, (float) bounds[2 + i], 0.0f, ends[i]);
    }
    for (int plane = 0; plane < 6; plane++) {
        const float *p = view->planes[plane];
        float a = ends[0][0]*p[0] + ends[0][1]*p[1] + ends[0][2]*p[2] + p[3];
        float b = ends[1][0]*p[0] + ends[1][1]*p[1] + ends[1][2]*p[2] + p[3];
        if (a < -radius && b < -radius) return 0;
    }
    float screenX[2], depth[2];
    for (int i = 0; i < 2; i++) {
        float p[4];
        throughRows(&onto->row[0][0], 0.0f, (float) bounds[2 + i], 0.0f, p);
        depth[i] = viewportDepth(view, p[2] / p[3]);
        if (capsule != NULL) {
            screenX[i] = view->centreX + p[0] / p[3];
            capsule[2 * i] = screenInt(screenX[i]);
            capsule[2 * i + 1] = screenInt(view->centreY + p[1] / p[3]);
        }
    }
    const Fog *fog = distanceFog();
    *applyFog = fog->range > 0.0f && fmaxf(depth[0], depth[1]) > fog->from;
    if (capsule == NULL) return 1;
    int i = ends[0][2] > ends[1][2] ? 0 : 1;
    const float *camera = matrixRows(cameraMatrix());
    float edge[4];
    matrixTransform(&view->worldToClip, ends[i][0] + radius * camera[0],
        ends[i][1] + radius * camera[4], ends[i][2] + radius * camera[8], edge);
    float edgeX = view->centreX + view->halfWidth * (edge[0] / edge[3]);
    capsule[4] = screenInt(nearbyintf(fabsf(edgeX - screenX[i])));
    capsule[5] = 1;
    return 1;
}

/**
 * The upright cylinder a model fits inside, as the client sees it.
 *
 * This is what makes a thing in the world clickable. The client tests the mouse against the
 * cylinder first and only asks the model itself when the cylinder says yes, so a cylinder that
 * is never worked out leaves everything in the world unclickable however well the model answers.
 *
 * It is two points and a radius: the middle of the model at its lowest and at its highest, each
 * put through the camera and divided by how far away it ended up, and how far the radius reaches
 * across the screen beside whichever of the two is nearer. An end behind the near plane is pulled
 * along the line to the plane rather than dropped, and a model with both ends behind it is left
 * alone, which is how the client is told it cannot be clicked.
 *
 * The last of the six the client reads is what says an answer was written at all.
 */
static void pickingCylinder(void *model, const float *seen, int zoom, jint *into) {
    const Projection *view = projection();

    int bounds[6];
    modelBounds(model, bounds);

    float middle[2] = {
        (float) ((bounds[0] + bounds[1]) >> 1),
        (float) ((bounds[4] + bounds[5]) >> 1)
    };
    float radius = (float) modelRadius(model);

    float low[ROWS];
    float high[ROWS];
    throughRows(seen, middle[0], (float) bounds[2], middle[1], low);
    throughRows(seen, middle[0], (float) bounds[3], middle[1], high);

    float near = view->near;
    float bottomAcross = 0.0f;
    float bottomDown = 0.0f;
    float topAcross = 0.0f;
    float topDown = 0.0f;
    int bottomBehind = 1;

    if (low[2] >= near) {
        float away = zoom < 0 ? low[2] : (float) zoom;
        float inv = 1.0f / away;
        bottomAcross = (low[0] * view->scaleX) * inv + view->centreX;
        bottomDown = (low[1] * view->scaleY) * inv + view->centreY;
        bottomBehind = 0;
    }

    int settled = 0;

    if (high[2] >= near) {
        float away = zoom < 0 ? high[2] : (float) zoom;
        float inv = 1.0f / away;
        topAcross = (high[0] * view->scaleX) * inv + view->centreX;
        topDown = (high[1] * view->scaleY) * inv + view->centreY;
        settled = !bottomBehind;
    }

    if (!settled && near > low[2]) {
        if (near > high[2]) {
            return;
        }

        float along = (high[2] - near) / (high[2] - low[2]);
        float inv = 1.0f / (zoom < 0 ? near : (float) zoom);
        float px = high[0] + (high[0] - low[0]) * along;
        float py = high[1] + (high[1] - low[1]) * along;
        bottomAcross = (px * view->scaleX) * inv + view->centreX;
        bottomDown = (py * view->scaleY) * inv + view->centreY;
    } else if (!settled && near > high[2]) {
        float along = (low[2] - near) / (low[2] - high[2]);
        float inv = 1.0f / (zoom < 0 ? near : (float) zoom);
        float px = low[0] + (low[0] - high[0]) * along;
        float py = low[1] + (low[1] - high[1]) * along;
        topAcross = (px * view->scaleX) * inv + view->centreX;
        topDown = (py * view->scaleY) * inv + view->centreY;
    }

    float across;
    if (low[2] > high[2]) {
        float away = zoom < 0 ? low[2] : (float) zoom;
        across = ((radius + low[0]) * view->scaleX) / away + view->centreX - bottomAcross;
    } else {
        float away = zoom < 0 ? high[2] : (float) zoom;
        across = ((radius + high[0]) * view->scaleX) / away + view->centreX - topAcross;
    }

    into[0] = (jint) bottomAcross;
    into[1] = (jint) bottomDown;
    into[2] = (jint) topAcross;
    into[3] = (jint) topDown;
    into[4] = (jint) across;
    into[5] = 1;
}

/**
 * Draws one model through one matrix.
 */
/**
 * Where each light sits in the model's own frame.
 *
 * A model is drawn from the vertices it keeps rather than from where they end up, so the lights
 * come to the model instead. The matrix is turned about by reading it down its columns, which is
 * the undoing of it for as long as the client only ever turns and moves a model.
 */
static void bringLightsIn(const float *rows, int lights, float nearby[][4]) {
    for (int light = 0; light < lights; light++) {
        const PointLight *lit = pointLight(light);

        float acrossFrom = lit->place[0] - rows[12];
        float downFrom = lit->place[1] - rows[13];
        float awayFrom = lit->place[2] - rows[14];

        for (int lane = 0; lane < 4; lane++) {
            nearby[light][lane] = acrossFrom * rows[lane * 4]
                + downFrom * rows[lane * 4 + 1]
                + awayFrom * rows[lane * 4 + 2];
        }
    }
}

/**
 * One corner's colour once the lights near it are added.
 *
 * A face the model said to shade flat faces the way the face does, and every other corner faces
 * the way its vertex does, which is the same choice the sun is worked out with.
 */
static inline uint32_t litByNearbyFast(const float *held, const Normal *normals, int isFlat,
        int face, int vertex, uint32_t colour, const float nearby[][4]) {
    if (normals == NULL) {
        return colour;
    }

    const float *place = &held[(size_t) vertex * MODEL_VERTEX_STRIDE];
    const Normal *normal = isFlat ? &normals[face] : &normals[vertex];

    return pointLitColour(colour, place, normal, nearby);
}

static inline int triangleHasRows(float ay, float by, float cy, int clipHeight) {
    if (!isfinite(ay) || !isfinite(by) || !isfinite(cy)) {
        return 0;
    }
    float minY = fminf(ay, fminf(by, cy));
    float maxY = fmaxf(ay, fmaxf(by, cy));
    if (maxY < 1.0f || minY >= (float) clipHeight) {
        return 0;
    }
    float ty = minY < -1000000.0f ? -1000000.0f : (minY > 1000000.0f ? 1000000.0f : minY);
    float byC = maxY < -1000000.0f ? -1000000.0f : (maxY > 1000000.0f ? 1000000.0f : maxY);
    int topRow = (int) ty;
    int bottomRow = (int) byC;
    int row = topRow < 0 ? 0 : topRow;
    return row < clipHeight && bottomRow > row;
}

typedef struct {
    int texId;
    const Texture *texture;
    const uint32_t *pixels;
    int repeat;
    int blend;
    int skipEmpty;
    float slidU;
    float slidV;
} ModelTexCache;

/**
 * Whether the whole model can be thrown away without looking at a single face.
 *
 * The model is stood in for by a cylinder: the two ends of its upright reach, and one radius
 * around them. Both ends go through the matrix, and the cylinder is then measured against the
 * near and far planes and against the four edges of the picture.
 *
 * The one radius is the reach across, and it is used for the upright measurement as well as for
 * the two across it. That makes the cylinder taller than the model, which only ever keeps a
 * model that could have been thrown away.
 *
 * What the two across are divided by is the whole of the difference between the two pictures.
 * The eye's picture divides by the far end of the cylinder, so that a model standing further
 * back is measured smaller. A picture taken from no particular place divides by how much smaller
 * it was asked to be, and distance does not come into it.
 */
static int wholeModelIsOut(void *model, const float *rows, int smaller) {
    const Projection *view = projection();

    int reach[6];
    modelBounds(model, reach);
    float radius = (float) modelRadius(model);

    float low[ROWS];
    float high[ROWS];
    for (int lane = 0; lane < ROWS; lane++) {
        low[lane] = (float) reach[2] * rows[4 + lane] + rows[12 + lane];
        high[lane] = (float) reach[3] * rows[4 + lane] + rows[12 + lane];
    }

    float nearest = fminf(low[2], high[2]) - radius;
    float furthest = fmaxf(low[2], high[2]) + radius;

    if (nearest >= view->far || view->near >= furthest) {
        return 1;
    }

    float inv = 1.0f / (smaller < 0 ? furthest : (float) smaller);
    float leftEdge = (float) raster.clipLeft - view->centreX;
    float rightEdge = (float) raster.clipRight - view->centreX;
    float topEdge = (float) raster.clipTop - view->centreY;
    float bottomEdge = (float) raster.clipBottom - view->centreY;

    float leftmost = ((fminf(low[0], high[0]) - radius) * view->scaleX) * inv;
    float rightmost = ((fmaxf(low[0], high[0]) + radius) * view->scaleX) * inv;

    if (leftmost >= rightEdge || leftEdge >= rightmost) {
        return 1;
    }

    float topmost = ((fminf(low[1], high[1]) - radius) * view->scaleY) * inv;
    float bottommost = ((fmaxf(low[1], high[1]) + radius) * view->scaleY) * inv;

    return topmost >= bottomEdge || topEdge >= bottommost;
}

/**
 * Whether a face is one of those drawn after the rest.
 *
 * A face wearing a texture that says how much of itself shows is drawn through what is behind it
 * and records no distance, so nothing drawn after it can be hidden by it. Every such face is
 * therefore left until the faces that do record a distance have been drawn, or the trunk of a
 * tree comes out in front of the leaves standing between it and the eye.
 */
static int seenThroughFace(const void *model, const short *faceTexture, int face) {
    if (modelFaceAlpha(model, face) != 0) {
        return 1;
    }

    if (faceTexture == NULL || faceTexture[face] == -1) {
        return 0;
    }

    const TextureMetrics *metrics = textureMetricsFor((unsigned short) faceTexture[face]);
    return metrics != NULL && metrics->alphaBlendMode == SEEN_THROUGH_ITSELF;
}

/**
 * How much of a billboard's size the client counts as the whole of it, which an animation scales
 * away from and no animation here touches.
 */
enum { BILLBOARD_WHOLE = 128 };

/**
 * Draws the square the client hangs off one face of a model.
 *
 * A billboard sits at the middle of the face it hangs off and stays square to the picture however
 * the model is turned, which is what makes it a billboard rather than a face. It is drawn as a
 * filled circle where it wears no texture the player has left on, and as its texture stretched
 * over the square where it does.
 */
static void drawBillboard(const void *model, int which, const float *mv, int smaller,
                          const short *faceA, const short *faceB, const short *faceC) {
    int face;
    int wide;
    int high;
    int texture;
    int colourOp;
    int blendMode;
    uint32_t colour;
    float scaleX;
    float scaleY;
    float offsetX;
    float offsetY;

    modelBillboardFull(model, which, &face, &wide, &high, &texture, &colourOp, &blendMode,
        &colour, &scaleX, &scaleY, &offsetX, &offsetY);

    if (face < 0 || face >= modelFaceCount(model) || texture < 0 || texture == 0xFFFF
        || faceA == NULL || faceB == NULL || faceC == NULL) {
        return;
    }

    const float *held = modelVertices(model);
    int vCount = modelVertexCount(model);
    if (held == NULL || vCount <= 0) {
        return;
    }
    int i = (unsigned short) faceA[face];
    int j = (unsigned short) faceB[face];
    int k = (unsigned short) faceC[face];
    if (i >= vCount || j >= vCount || k >= vCount) {
        return;
    }
    const float *vi = held + (size_t) i * MODEL_VERTEX_STRIDE;
    const float *vj = held + (size_t) j * MODEL_VERTEX_STRIDE;
    const float *vk = held + (size_t) k * MODEL_VERTEX_STRIDE;

    float x = ((vj[0] + vk[0]) + vi[0]) * (1.0f / 3.0f);
    float y = ((vi[1] + vj[1]) + vk[1]) * (1.0f / 3.0f);
    float z = ((vi[2] + vj[2]) + vk[2]) * (1.0f / 3.0f);

    float px = ((z * mv[8] + y * mv[4]) + x * mv[0]) + mv[12];
    float py = ((z * mv[9] + y * mv[5]) + x * mv[1]) + mv[13];
    float depthZ = ((z * mv[10] + y * mv[6]) + x * mv[2]) + mv[14];

    const Projection *view = projection();
    if (!(depthZ > view->near)) {
        return;
    }

    float inverse, depth;
    int cx, cy;
    if (view->hasMatrix) {
        /* 742 model billboards face the camera and use the same projection as their parent face. */
        float p[4];
        matrixTransform(&view->matrix, px + offsetX, py + offsetY, depthZ, p);
        if (p[3] <= 0.0f || p[2] < -p[3] || p[2] > p[3]) return;
        inverse = 1.0f / p[3];
        cx = (int) (view->centreX + view->halfWidth * (p[0] * inverse));
        cy = (int) (view->centreY + view->halfHeight * (p[1] * inverse));
        depth = viewportDepth(view, (p[2] * inverse + 1.0f) * 0.5f);
    } else {
        inverse = 1.0f / (smaller < 0 ? depthZ : (float) smaller);
        cx = (int) ((((px + offsetX) * view->scaleX) * inverse) + view->centreX);
        cy = (int) ((((py + offsetY) * view->scaleY) * inverse) + view->centreY);
        depth = smaller < 0
            ? ((depthZ * view->far) - (view->far * view->near)) / ((view->far - view->near) * depthZ)
            : (depthZ - view->near) / (view->far - view->near);
    }
    int hw = (int) ((((float) wide * scaleX) * view->scaleX) * inverse);
    int hh = (int) ((((float) high * scaleY) * view->scaleY) * inverse);

    if (hw <= 0 || hh <= 0) {
        return;
    }

    const Texture *tex = textureFor((unsigned short) texture);
    if (tex == NULL) {
        return;
    }

    drawTextureOverRect(texturePixels(tex),
        cx - hw, cy - hh, hw * 2, hh * 2, depth,
        colourOp, (int) colour, blendMode, 1);
}

/** How many times over the faces of a model are walked, once for each way they are drawn. */
enum { PASSES = 2 };

/**
 * How many runs each pass makes over the faces, once for those that wear a texture and once for
 * those that do not.
 */
enum { SWEEPS = 2 };

/**
 * Which run of a pass a face is drawn in.
 *
 * The toolkit this replaces stores a model's faces in two runs when it builds it: first every
 * face that wears a texture, then every face that does not, each in the order the client gave
 * them. It then draws them in that order. Two faces that meet exactly are settled by which one is
 * drawn second, so a bare face listed before a textured one it meets still covers it.
 */
static int sweepOf(const short *faceTexture, int face) {
    return faceTexture == NULL || faceTexture[face] == -1 ? 1 : 0;
}

static int *modelFaceBuckets;
static int modelFaceBucketsRoom;

static inline void renderModelFace(
    void *model, int face, int vertices, int lights,
    const float nearby[][4], const uint32_t *shade,
    const short *faceA, const short *faceB, const short *faceC,
    const short *faceColour, const short *faceTexture,
    const signed char *faceAlphaArr, const signed char *shadingArr,
    const int *faceBillboardArr, const float *placedUV,
    int mirrored, int ambient,
    const FogCache *fc, ModelTexCache *tc, int clipHeight,
    const float *held, const Normal *vNormals, const Normal *fNormals
) {
    int aIdx = (unsigned short) faceA[face];
    int bIdx = (unsigned short) faceB[face];
    int cIdx = (unsigned short) faceC[face];
    const Projected *a = &projected[aIdx];
    const Projected *b = &projected[bIdx];
    const Projected *c = &projected[cIdx];
    int shading = shadingArr == NULL ? SHADED_SMOOTH : (int) shadingArr[face];
    int alpha = faceAlphaArr == NULL ? 0 : (unsigned char) faceAlphaArr[face];
    int texId = faceTexture == NULL ? -1 : faceTexture[face];

    uint32_t unlit = 0;
    if (shade == NULL) {
        unlit = unlitColour(faceColour == NULL ? 0 : faceColour[face] & 0xFFFF, ambient);

        if (texId != -1) {
            if (texId != tc->texId) {
                tc->texId = -1;
            }
            const TextureMetrics *metrics = texId == tc->texId && tc->texture != NULL
                ? textureMetrics(tc->texture)
                : textureMetricsFor((unsigned short) texId);
            if (metrics != NULL) {
                unlit = texturedUnlitColour(unlit, ambient, metrics->alpha, metrics->brightness);
            }
        }
    }

    const Texture *texture = NULL;
    if (texId != -1) {
        if (texId == tc->texId) {
            texture = tc->texture;
        } else {
            texture = textureFor((unsigned short) texId);
            if (texture != NULL) {
                const TextureMetrics *metrics = textureMetrics(texture);
                tc->texId = texId;
                tc->texture = texture;
                tc->pixels = texturePixels(texture);
                tc->repeat = metrics->repeatsU || metrics->repeatsV;
                tc->blend = metrics->alphaBlendMode == SEEN_THROUGH_ITSELF;
                tc->skipEmpty = metrics->alphaBlendMode == EMPTY_WHERE_NOT_THERE;
                tc->slidU = 0.0f;
                tc->slidV = 0.0f;
                textureOffsets(texture, &tc->slidU, &tc->slidV);
            } else {
                tc->texId = -1;
            }
        }
    }

    int hanging = faceBillboardArr == NULL ? -1 : faceBillboardArr[face];
    if (hanging != -1 || !triangleHasRows(a->y, b->y, c->y, clipHeight)) {
        (void) vertices;
        return;
    }

    uint32_t colours[3];
    if (shade == NULL) {
        colours[0] = unlit;
        colours[1] = unlit;
        colours[2] = unlit;
    } else {
        colours[0] = shade[face * 3];
        colours[1] = shade[face * 3 + 1];
        colours[2] = shade[face * 3 + 2];
    }

    if (lights > 0) {
        int isFlat = modelFaceIsFlat(model, face);
        const Normal *normals = isFlat ? fNormals : vNormals;
        colours[0] = litByNearbyFast(held, normals, isFlat, face, aIdx, colours[0], nearby);
        colours[1] = litByNearbyFast(held, normals, isFlat, face, bIdx, colours[1], nearby);
        colours[2] = litByNearbyFast(held, normals, isFlat, face, cIdx, colours[2], nearby);
    }

    if (shading == DRAWN_BLACK) {
        colours[0] = colours[1] = colours[2] = 0;
    }

    uint32_t alphaMask = (uint32_t) (255 - alpha) << 24;
    colours[0] = (colours[0] & 0xFFFFFFu) | alphaMask;
    colours[1] = (colours[1] & 0xFFFFFFu) | alphaMask;
    colours[2] = (colours[2] & 0xFFFFFFu) | alphaMask;

    Corner walked[3];
    int alone = texture == NULL;
    cornerAtFast(&walked[0], a, colours[0], alone, fc);
    cornerAtFast(&walked[1], b, colours[1], alone, fc);
    cornerAtFast(&walked[2], c, colours[2], alone, fc);

    faceShows = alpha == 0 ? WHOLLY_SOLID : 0xFF - alpha;

    texels = NULL;
    if (texture != NULL) {
        float slidU = tc->slidU;
        float slidV = tc->slidV;

        texels = tc->pixels;
        texelsRepeat = tc->repeat;
        texelsBlend = tc->blend;
        texelsSkipEmpty = tc->skipEmpty;

        for (int corner = 0; corner < 3; corner++) {
            int uvCorner = (mirrored && corner != 0) ? (3 - corner) : corner;
            float acrossTexture = placedUV == NULL
                ? FACE_CORNERS[uvCorner][0]
                : placedUV[(face * 3 + uvCorner) * 2];
            float downTexture = placedUV == NULL
                ? FACE_CORNERS[uvCorner][1]
                : placedUV[(face * 3 + uvCorner) * 2 + 1];

            onTexture(&walked[corner], acrossTexture + slidU, downTexture + slidV);
        }
    }

    fillTriangle(&walked[0], &walked[1], &walked[2]);
    (void) vertices;
}

static void renderModel(void *model, const void *matrix, jint *cylinder, int smaller) {
    if (model == NULL || matrix == NULL || raster.pixels == NULL || raster.depths == NULL) {
        return;
    }

    int vertices = modelVertexCount(model);
    int faces = modelFaceCount(model);
    if (vertices <= 0 || faces <= 0) {
        return;
    }

    const Projection *view = projection();
    const void *camera = cameraMatrix();

    Transform combined;
    if (camera == NULL) {
        memcpy(&combined, matrix, sizeof(Transform));
    } else {
        matrixCompose(matrix, camera, &combined);
    }

    const float *combinedRows = &combined.row[0][0];
    if (!view->hasMatrix && wholeModelIsOut(model, combinedRows, smaller)) {
        return;
    }

    Transform projector = pictureOf(smaller);
    Transform onto = after(combinedRows, &projector);
    int applyFog = 1;
    if (view->hasMatrix) {
        if (!visibleMatrixModel(model, matrix, &onto, view, cylinder, &applyFog)) return;
    } else if (cylinder != NULL) {
        pickingCylinder(model, combinedRows, smaller, cylinder);
    }

    const float *place = matrixRows(matrix);

    float nearby[POINT_LIGHTS][4];
    int lights = modelNeedsNormals(model) ? pointLightCount() : 0;
    if (lights > 0) {
        bringLightsIn(place, lights, nearby);
    }

#ifndef SW3D_WASM
    tileRedly = 0;
#endif

    if (raster.pixels == NULL || raster.depths == NULL) {
        return;
    }

    if (!room((void **) &projected, &projectedRoom, vertices, sizeof(Projected))) {
        return;
    }

    FogCache fc;
    loadFogCache(&fc);

    float acrossFromClip = view->centreX - (float) raster.clipLeft;
    float downFromClip = view->centreY - (float) raster.clipTop;
    int clipHeight = raster.clipBottom - raster.clipTop;
    const float *held = modelVertices(model);
    const Normal *vNormals = lights > 0 ? modelNormals(model) : NULL;
    const Normal *fNormals = lights > 0 ? modelFaceNormals(model) : NULL;
    int isUnder = underwater()->under;

#ifdef __wasm_simd128__
    v128_t row0 = wasm_v128_load(onto.row[0]);
    v128_t row1 = wasm_v128_load(onto.row[1]);
    v128_t row2 = wasm_v128_load(onto.row[2]);
    v128_t row3 = wasm_v128_load(onto.row[3]);
    for (int vertex = 0; vertex < vertices; vertex++) {
        const float *v = held + (size_t) vertex * MODEL_VERTEX_STRIDE;
        float x = v[0];
        float y = v[1];
        float z = v[2];
        v128_t pt = wasm_f32x4_add(
            wasm_f32x4_add(
                wasm_f32x4_add(
                    wasm_f32x4_mul(wasm_f32x4_splat(x), row0),
                    wasm_f32x4_mul(wasm_f32x4_splat(y), row1)),
                wasm_f32x4_mul(wasm_f32x4_splat(z), row2)),
            row3);
        float away = wasm_f32x4_extract_lane(pt, 3);
        v128_t div = wasm_f32x4_div(pt, wasm_f32x4_splat(away));
        float p2 = wasm_f32x4_extract_lane(pt, 2);

        Projected *landed = &projected[vertex];
        landed->away = away;
        float depth = signedAs(wasm_f32x4_extract_lane(div, 2), p2);
        landed->depth = viewportDepth(view, depth);
        landed->fade = isUnder ? fadeAt(place, x, y, z) : 0.0f;
        landed->visible = !beforeNear(view, p2, away, smaller);
        if (landed->visible) {
            landed->x = wasm_f32x4_extract_lane(div, 0) + acrossFromClip;
            landed->y = wasm_f32x4_extract_lane(div, 1) + downFromClip;
            landed->fogFade = applyFog ? fadedWithCache(landed->depth, &fc) : 0.0f;
        }
    }
#else
    for (int vertex = 0; vertex < vertices; vertex++) {
        float x = held[(size_t) vertex * MODEL_VERTEX_STRIDE];
        float y = held[(size_t) vertex * MODEL_VERTEX_STRIDE + 1];
        float z = held[(size_t) vertex * MODEL_VERTEX_STRIDE + 2];

        float point[ROWS];
        for (int lane = 0; lane < ROWS; lane++) {
            point[lane] = x * onto.row[0][lane] + y * onto.row[1][lane]
                + z * onto.row[2][lane] + onto.row[3][lane];
        }

        float away = point[3];

        Projected *landed = &projected[vertex];
        landed->away = away;
        float depth = signedAs(point[2] / away, point[2]);
        landed->depth = viewportDepth(view, depth);
        landed->fade = isUnder ? fadeAt(place, x, y, z) : 0.0f;
        landed->visible = !beforeNear(view, point[2], away, smaller);

        if (landed->visible) {
            landed->x = point[0] / away + acrossFromClip;
            landed->y = point[1] / away + downFromClip;
            landed->fogFade = applyFog ? fadedWithCache(landed->depth, &fc) : 0.0f;
        }
    }
#endif

    const short *faceA = modelFaceA(model);
    const short *faceB = modelFaceB(model);
    const short *faceC = modelFaceC(model);
    const short *faceColour = modelFaceColour(model);
    const short *faceTexture = modelFaceTexture(model);
    if (faceA == NULL || faceB == NULL || faceC == NULL) {
        return;
    }

    const signed char *faceAlphaArr = modelFaceAlphaArray(model);
    const signed char *shadingArr = modelShadingTypeArray(model);
    const int *faceBillboardArr = modelFaceBillboardArray(model);
    const float *placedUV = modelFaceUV(model);
    int mirrored = modelMirrored(model);
    int ambient = modelAmbient(model);
    const uint32_t *shade = modelShade(model);

    if (faceTexture == NULL && faceAlphaArr == NULL) {
        /* Fast path: untextured opaque model -- single pass, zero seenThroughFace calls. */
        texels = NULL;
        texelsBlend = 0;
        texelsSkipEmpty = 0;
        faceShows = WHOLLY_SOLID;

        for (int face = 0; face < faces; face++) {
            int aIdx = (unsigned short) faceA[face];
            int bIdx = (unsigned short) faceB[face];
            int cIdx = (unsigned short) faceC[face];
            if (aIdx >= vertices || bIdx >= vertices || cIdx >= vertices) {
                continue;
            }
            const Projected *a = &projected[aIdx];
            const Projected *b = &projected[bIdx];
            const Projected *c = &projected[cIdx];
            if (!a->visible || !b->visible || !c->visible) {
                continue;
            }
            if (isUnder && (a->fade >= 1.0f || b->fade >= 1.0f || c->fade >= 1.0f)) {
                continue;
            }
            float area = (b->x - a->x) * (c->y - a->y) - (c->x - a->x) * (b->y - a->y);
            if (area >= 0.0f) {
                continue;
            }
            int shading = shadingArr == NULL ? SHADED_SMOOTH : (int) shadingArr[face];
            if (shading == HIDDEN_AT_A_JOIN) {
                continue;
            }
            if (faceBillboardArr != NULL && faceBillboardArr[face] != -1) {
                continue;
            }
            if (!triangleHasRows(a->y, b->y, c->y, clipHeight)) {
                continue;
            }

            uint32_t colours[3];
            if (shade == NULL) {
                uint32_t unlit = unlitColour(faceColour == NULL ? 0 : faceColour[face] & 0xFFFF, ambient);
                colours[0] = unlit;
                colours[1] = unlit;
                colours[2] = unlit;
            } else {
                colours[0] = shade[face * 3];
                colours[1] = shade[face * 3 + 1];
                colours[2] = shade[face * 3 + 2];
            }

            if (lights > 0) {
                int isFlat = modelFaceIsFlat(model, face);
                const Normal *normals = isFlat ? fNormals : vNormals;
                colours[0] = litByNearbyFast(held, normals, isFlat, face, aIdx, colours[0], nearby);
                colours[1] = litByNearbyFast(held, normals, isFlat, face, bIdx, colours[1], nearby);
                colours[2] = litByNearbyFast(held, normals, isFlat, face, cIdx, colours[2], nearby);
            }

            if (shading == DRAWN_BLACK) {
                colours[0] = colours[1] = colours[2] = 0;
            }

            colours[0] = (colours[0] & 0xFFFFFFu) | 0xFF000000u;
            colours[1] = (colours[1] & 0xFFFFFFu) | 0xFF000000u;
            colours[2] = (colours[2] & 0xFFFFFFu) | 0xFF000000u;

            Corner walked0, walked1, walked2;
            cornerAtFast(&walked0, a, colours[0], 1, &fc);
            cornerAtFast(&walked1, b, colours[1], 1, &fc);
            cornerAtFast(&walked2, c, colours[2], 1, &fc);
            fillTriangle(&walked0, &walked1, &walked2);
        }
    } else if (room((void **) &modelFaceBuckets, &modelFaceBucketsRoom, faces * 3, sizeof(int))) {
        /* Classify surviving faces once on round 0 into buckets for rounds 1..3 (identical draw order). */
        layTexturePlain();
        ModelTexCache tc = { -1, NULL, NULL, 0, 0, 0, 0.0f, 0.0f };
        int *b1 = modelFaceBuckets;
        int *b2 = modelFaceBuckets + faces;
        int *b3 = modelFaceBuckets + faces * 2;
        int c1 = 0, c2 = 0, c3 = 0;

        for (int face = 0; face < faces; face++) {
            int aIdx = (unsigned short) faceA[face];
            int bIdx = (unsigned short) faceB[face];
            int cIdx = (unsigned short) faceC[face];
            if (aIdx >= vertices || bIdx >= vertices || cIdx >= vertices) {
                continue;
            }
            const Projected *a = &projected[aIdx];
            const Projected *b = &projected[bIdx];
            const Projected *c = &projected[cIdx];
            if (!a->visible || !b->visible || !c->visible) {
                continue;
            }
            if (isUnder && (a->fade >= 1.0f || b->fade >= 1.0f || c->fade >= 1.0f)) {
                continue;
            }
            float area = (b->x - a->x) * (c->y - a->y) - (c->x - a->x) * (b->y - a->y);
            if (area >= 0.0f) {
                continue;
            }
            int shading = shadingArr == NULL ? SHADED_SMOOTH : (int) shadingArr[face];
            if (shading == HIDDEN_AT_A_JOIN) {
                continue;
            }
            int alpha = faceAlphaArr == NULL ? 0 : (unsigned char) faceAlphaArr[face];
            if (alpha == WHOLLY_GONE) {
                continue;
            }

            int texId = faceTexture == NULL ? -1 : faceTexture[face];
            int sw = texId == -1 ? 1 : 0;
            int st = alpha != 0;
            if (!st && texId != -1) {
                if (texId == tc.texId) {
                    st = tc.blend;
                } else {
                    tc.texId = -1;
                    const TextureMetrics *m = textureMetricsFor((unsigned short) texId);
                    st = m != NULL && m->alphaBlendMode == SEEN_THROUGH_ITSELF;
                }
            }
            int r = (st << 1) | sw;
            if (r == 0) {
                renderModelFace(model, face, vertices, lights, nearby, shade,
                    faceA, faceB, faceC, faceColour, faceTexture,
                    faceAlphaArr, shadingArr, faceBillboardArr, placedUV, mirrored, ambient,
                    &fc, &tc, clipHeight, held, vNormals, fNormals);
            } else if (r == 1) {
                b1[c1++] = face;
            } else if (r == 2) {
                b2[c2++] = face;
            } else {
                b3[c3++] = face;
            }
        }

        for (int i = 0; i < c1; i++) {
            renderModelFace(model, b1[i], vertices, lights, nearby, shade,
                faceA, faceB, faceC, faceColour, faceTexture,
                faceAlphaArr, shadingArr, faceBillboardArr, placedUV, mirrored, ambient,
                &fc, &tc, clipHeight, held, vNormals, fNormals);
        }
        for (int i = 0; i < c2; i++) {
            renderModelFace(model, b2[i], vertices, lights, nearby, shade,
                faceA, faceB, faceC, faceColour, faceTexture,
                faceAlphaArr, shadingArr, faceBillboardArr, placedUV, mirrored, ambient,
                &fc, &tc, clipHeight, held, vNormals, fNormals);
        }
        for (int i = 0; i < c3; i++) {
            renderModelFace(model, b3[i], vertices, lights, nearby, shade,
                faceA, faceB, faceC, faceColour, faceTexture,
                faceAlphaArr, shadingArr, faceBillboardArr, placedUV, mirrored, ambient,
                &fc, &tc, clipHeight, held, vNormals, fNormals);
        }
    }

    texels = NULL;
    texelsBlend = 0;
    texelsSkipEmpty = 0;
    faceShows = WHOLLY_SOLID;

    int billboards = modelBillboardCount(model);
    if (billboards > 0) {
        for (int b = 0; b < billboards; b++) {
            drawBillboard(model, b, combinedRows, smaller, faceA, faceB, faceC);
        }
    }
}

/**
 * Draws one tile of the ground.
 *
 * A tile's corners are already where they belong in the world, so they go through the camera and
 * the projection and nothing else. Each face is filled between its three corners the same way a
 * model's face is, because that is what the toolkit fills it with.
 */
/**
 * Where a corner of a tile sits on the texture the tile wears.
 *
 * One tile covers the whole of its texture, whatever size the tile is, so a corner's place in its
 * own square is all that decides where it reads from. The last texel rather than the whole width
 * is what a corner at the far edge reaches, the same as a face of a model wearing the whole of
 * one.
 */
/**
 * Whether the three corners of a face all name the same texture laid at the same size.
 *
 * The client gives every corner of the ground the texture of whatever it stands nearest, so the
 * corners of a face disagree wherever one kind of ground meets another. A face whose corners
 * agree wears the one texture they name; one whose corners do not is blended from all three.
 */
static int cornersAgree(const void *tile, int face) {
    int wears = groundTileCornerTexture(tile, face * 3);
    int wide = groundTileCornerSize(tile, face * 3);

    for (int corner = 1; corner < 3; corner++) {
        if (groundTileCornerTexture(tile, face * 3 + corner) != wears
            || groundTileCornerSize(tile, face * 3 + corner) != wide) {
            return 0;
        }
    }

    return 1;
}

/**
 * Gathers the three textures a face is blended from, and gives each corner the whole of its own.
 *
 * Nothing is blended unless every one of the three is held, because a face drawn from two of
 * three is further from the truth than one drawn from the single texture its first corner names.
 */
static int blendTextures(const void *tile, int face, int tileSize, int x, int z,
                         int wears0, const Texture *tex0, Corner *walked) {
    int prevWears = wears0;
    const Texture *prevTex = tex0;
    for (int corner = 0; corner < 3; corner++) {
        int wears = corner == 0 ? wears0 : groundTileCornerTexture(tile, face * 3 + corner);
        const Texture *texture;
        if (corner == 0) {
            texture = tex0;
        } else if (wears == prevWears) {
            texture = prevTex;
        } else {
            texture = wears == -1 ? NULL : textureFor(wears);
            prevWears = wears;
            prevTex = texture;
        }

        if (texture == NULL) {
            blended[0] = NULL;
            return 0;
        }

        int own = groundTileCornerSize(tile, face * 3 + corner);
        blended[corner] = texturePixels(texture);
        layTextureAt(corner, tileSize, own <= 0 ? tileSize : own, x, z, 1);
        walked[corner].mix[0] = corner == 0 ? WHOLE_SHARE : 0;
        walked[corner].mix[1] = corner == 1 ? WHOLE_SHARE : 0;
    }

    return 1;
}

/**
 * Says once for each pair of sizes how a tile wearing a shadow lays its texture, when the client
 * is started with SW3D_GROUND_SIZES set.
 *
 * How a tile is laid out on its texture is worked out from the two together, and the ground the
 * client lays is the only place the pairs it really asks for can be seen. It lays hardly any of
 * it at the width of a tile, and most of it wider than one.
 */
#ifdef SW3D_WASM
static inline void sizesSeen(int tileSize, int wide, float laidAt) {
    (void) tileSize; (void) wide; (void) laidAt;
}
static inline void groundTextureMissing(int wears) {
    (void) wears;
}
#else
static void sizesSeen(int tileSize, int wide, float laidAt) {
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_GROUND_SIZES") != NULL;
    }

    if (!listening) {
        return;
    }

    enum { KEPT = 32 };
    static int seenTile[KEPT];
    static int seenWide[KEPT];
    static int seen;

    for (int at = 0; at < seen; at++) {
        if (seenTile[at] == tileSize && seenWide[at] == wide) {
            return;
        }
    }

    if (seen < KEPT) {
        seenTile[seen] = tileSize;
        seenWide[seen] = wide;
        seen++;
    }

    fprintf(stderr, "sw3d ground: a tile %d across wearing a texture laid %d across,"
            " a place on the tile brought to one on the texture by %.3f\n",
            tileSize, wide, (double) laidAt);
}

/**
 * Says once for each texture the ground asks for and cannot have, when the client is started with
 * SW3D_GROUND_BARE set.
 *
 * A face whose texture the toolkit cannot hand over is drawn in the flat colour of its corners,
 * which for ground that is mostly its texture comes out as a wash of nothing. Nought here means a
 * face the client named no texture for at all, which is ordinary.
 */
static void groundTextureMissing(int wears) {
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_GROUND_BARE") != NULL;
    }

    if (!listening) {
        return;
    }

    enum { KEPT = 24 };
    static int seen[KEPT];
    static int count;

    for (int at = 0; at < count; at++) {
        if (seen[at] == wears) {
            return;
        }
    }

    if (count < KEPT) {
        seen[count] = wears;
        count++;
    }

    if (wears == -1) {
        fprintf(stderr, "sw3d ground: a face wearing no texture\n");
    } else {
        fprintf(stderr, "sw3d ground: no texture to hand over for %d\n", wears);
    }
}
#endif

static void layTextureOnTile(const void *ground, const void *tile, int face, int tileSize,
                             float tileUVOver, int x, int z, const unsigned char *shadow, Corner *walked) {
    texels = NULL;
    texelsBlend = 0;
    texelsSkipEmpty = 0;
    blended[0] = NULL;
    faceShows = WHOLLY_SOLID;
#ifndef SW3D_WASM
    faceSeenThrough = 0;
#endif

    shadowTexels = NULL;

#ifndef SW3D_WASM
    faceBare = switchedOff("SW3D_GROUND_PAINT");
#endif

    int wears = groundTileFaceTexture(tile, face);
    if (wears == -1) {
        groundTextureMissing(-1);
        return;
    }

    const Texture *texture = textureFor(wears);
    if (texture == NULL) {
        groundTextureMissing(wears);
#ifndef SW3D_WASM
        faceBare = switchedOff("SW3D_GROUND_BARE");
#endif
        return;
    }

    faceShows = underwater()->under ? WHOLLY_SOLID : groundDrawsThrough(ground, wears);
#ifndef SW3D_WASM
    faceSeenThrough = faceShows != 0 && switchedOff("SW3D_WATER_PAINT");
#endif

    if (switchedOff("SW3D_GROUND_UNTEXTURED")) {
        return;
    }

    texels = texturePixels(texture);
    texelsRepeat = 1;
    shadowTexels = shadow;

    int wide = groundTileFaceSize(tile, face);
    if (wide <= 0) {
        wide = tileSize;
    }

    int blends = !cornersAgree(tile, face);
    tileCarried = !blends && wide != tileSize && shadow == NULL;

    layTextureAt(0, tileSize, wide, x, z, tileCarried);
    sizesSeen(tileSize, wide, blendedWider[0]);

    if (blends) {
        blendTextures(tile, face, tileSize, x, z, wears, texture, walked);
    }

    float over = tileUVOver;

    for (int corner = 0; corner < 3; corner++) {
        float across;
        float along;
        groundTileLocalUV(tile, face * 3 + corner, &across, &along);

        if (tileCarried) {
            onTexture(&walked[corner],
                across * over * blendedWider[0] + blendedFromAcross[0],
                along * over * blendedWider[0] + blendedFromDown[0]);
        } else {
            onTexture(&walked[corner], across * over, along * over);
        }
    }
}

/**
 * Whether a face of the ground is turned towards the eye once it has landed on the picture.
 *
 * The ground is drawn from one side only. A face wound the other way round is the underside of
 * the world, and drawing it would let the ground show through itself wherever the eye gets below
 * it. Which way a face is wound is the sign of the area it covers once it has been laid down.
 *
 * A model is not treated this way. The client hands a model over already knowing which of its
 * faces are worth drawing, and the ground it works out here.
 */
static int facesTheEye(const Projected *a, const Projected *b, const Projected *c) {
    float acrossA = a->x - b->x;
    float downA = a->y - b->y;
    float acrossC = c->x - b->x;
    float downC = c->y - b->y;

    return acrossA * downC > downA * acrossC;
}

/**
 * A running count of what becomes of the tiles the client asks for, kept only when the client is
 * started with somewhere to write it.
 */
#ifndef SW3D_WASM
static struct {
    int asked;
    int missing;
    int faces;
    int behindTheEye;
    int tooNear;
    int tooFar;
    int turnedAway;
    int hollow;
    int drawn;
    int offPicture;
    int behind;

    float nearest;
    float farthest;

    float laidFurthest;

    float fadedLeast;
    float fadedMost;
} tally = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1.0e30f, -1.0e30f, -1.0e30f, 2.0f, -1.0f};

static const void *tallying;

static void tallied(const char *what) {
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_GROUND_TALLY") != NULL;
    }

    if (!listening) {
        return;
    }

    if (what != NULL) {
        const Projection *view = projection();
        fprintf(stderr, "sw3d ground %p: %d asked, %d not held, %d faces, %d off (%d too near,"
                " %d too far), %d turned away, %d hollow, %d drawn, %d off the picture,"
                " %d behind what was there; away %.1f..%.1f, furthest laid %.1f,"
                " faded %.3f..%.3f, near %.1f far %.1f\n",
                tallying,
                tally.asked, tally.missing, tally.faces, tally.behindTheEye, tally.tooNear,
                tally.tooFar, tally.turnedAway, tally.hollow, tally.drawn, tally.offPicture,
                tally.behind,
                (double) tally.nearest, (double) tally.farthest, (double) tally.laidFurthest,
                (double) tally.fadedLeast, (double) tally.fadedMost,
                (double) view->near, (double) view->far);
        fflush(stderr);
        tally = (typeof(tally)) {0};
        tally.nearest = 1.0e30f;
        tally.farthest = -1.0e30f;
        tally.laidFurthest = -1.0e30f;
        tally.fadedLeast = 2.0f;
        tally.fadedMost = -1.0f;
        return;
    }

    if (tally.asked >= 20000) {
        tallied("");
    }
}
#endif

/** What a corner's top byte is laid down at, kept at the width the light is. */
enum { LEFT_WHOLLY_STANDING = 0xFF00 };

static inline void groundCornerAtFast(Corner *corner, const Projected *point, uint32_t colour,
                                      float wet, uint32_t waterColour, int alone,
                                      const FogCache *fc) {
    corner->mix[0] = 0;
    corner->mix[1] = 0;
    corner->x = point->x;
    corner->y = point->y;
    corner->depth = point->depth;
    corner->u = 0.0f;
    corner->v = 0.0f;
    corner->w = 0.0f;

    float away = point->fogFade;
    corner->faded = away;

#ifdef __wasm_simd128__
    v128_t vZero = wasm_f32x4_splat(0.0f);
    v128_t vC16 = wasm_i16x8_shl(
        wasm_u16x8_extend_low_u8x16(wasm_i32x4_splat((int32_t) colour)), 8);
    v128_t vLit = wasm_f32x4_convert_u32x4(wasm_u32x4_extend_low_u16x8(vC16));

    if (away == 0.0f && wet == 0.0f) {
        wasm_v128_store(corner->colour, wasm_i64x2_shuffle(vC16, vZero, 0, 2));
        wasm_v128_store(corner->colourWhole, vLit);
        wasm_v128_store(corner->waterWhole, vZero);
        return;
    }

    v128_t vLeft = wasm_f32x4_splat(1.0f - away);
    v128_t vDiffuse, vAdditive;
    if (__builtin_expect(wet == 0.0f, 1)) {
        vDiffuse = wasm_f32x4_mul(vLit, vLeft);
        vAdditive = wasm_f32x4_mul(fc->vFog, wasm_f32x4_splat(away));
    } else {
        v128_t vW16 = wasm_i16x8_shl(
            wasm_u16x8_extend_low_u8x16(wasm_i32x4_splat((int32_t) waterColour)), 8);
        v128_t vWater = wasm_f32x4_convert_u32x4(wasm_u32x4_extend_low_u16x8(vW16));
        vDiffuse = wasm_f32x4_mul(wasm_f32x4_mul(vLit, wasm_f32x4_splat(1.0f - wet)), vLeft);
        vAdditive = wasm_f32x4_add(
            wasm_f32x4_mul(fc->vFog, wasm_f32x4_splat(away)),
            wasm_f32x4_mul(wasm_f32x4_mul(vWater, wasm_f32x4_splat(wet)), vLeft));
    }

    if (alone) {
        v128_t vSum = wasm_f32x4_add(vDiffuse, vAdditive);
        wasm_v128_store(corner->colourWhole, vSum);
        wasm_v128_store(corner->waterWhole, vZero);
        v128_t vSumI = wasm_u32x4_trunc_sat_f32x4(vSum);
        wasm_v128_store(corner->colour, wasm_u16x8_narrow_i32x4(vSumI, vZero));
    } else {
        wasm_v128_store(corner->colourWhole, vDiffuse);
        wasm_v128_store(corner->waterWhole, vAdditive);
        v128_t vDiffI = wasm_u32x4_trunc_sat_f32x4(vDiffuse);
        v128_t vAddI = wasm_u32x4_trunc_sat_f32x4(vAdditive);
        wasm_v128_store(corner->colour, wasm_u16x8_narrow_i32x4(vDiffI, vAddI));
    }
#else
    if (away == 0.0f && wet == 0.0f) {
        uint16_t c0 = (uint16_t) ((colour & 0xFFu) << 8);
        uint16_t c1 = (uint16_t) (((colour >> 8) & 0xFFu) << 8);
        uint16_t c2 = (uint16_t) (((colour >> 16) & 0xFFu) << 8);
        uint16_t c3 = (uint16_t) (((colour >> 24) & 0xFFu) << 8);
        corner->colour[0] = c0;
        corner->colour[1] = c1;
        corner->colour[2] = c2;
        corner->colour[3] = c3;
        corner->colourWhole[0] = (float) c0;
        corner->colourWhole[1] = (float) c1;
        corner->colourWhole[2] = (float) c2;
        corner->colourWhole[3] = (float) c3;
        corner->water[0] = 0;
        corner->water[1] = 0;
        corner->water[2] = 0;
        corner->water[3] = 0;
        corner->waterWhole[0] = 0.0f;
        corner->waterWhole[1] = 0.0f;
        corner->waterWhole[2] = 0.0f;
        corner->waterWhole[3] = 0.0f;
        return;
    }

    uint32_t fogColour = fc->colour;
    float left = 1.0f - away;

    for (int part = 0; part < CHANNELS; part++) {
        float lit = (float) ((colour >> (part * 8) & 0xFF) << 8);
        float fog = (float) ((fogColour >> (part * 8) & 0xFF) << 8);
        float water = (float) ((waterColour >> (part * 8) & 0xFF) << 8);

        float diffuse = (lit * (1.0f - wet)) * left;
        float additive = fog * away + ((water * wet) * left);
        if (alone) {
            corner->colourWhole[part] = diffuse + additive;
            corner->colour[part] = (uint16_t) corner->colourWhole[part];
            corner->waterWhole[part] = 0.0f;
            corner->water[part] = 0;
        } else {
            corner->colourWhole[part] = diffuse;
            corner->colour[part] = (uint16_t) corner->colourWhole[part];
            corner->waterWhole[part] = additive;
            corner->water[part] = (uint16_t) corner->waterWhole[part];
        }
    }
#endif
}

/** How far before the far edge of the world the bed starts coming up to meet the water. */
static const float LIFT_BEGINS_BEFORE_THE_EDGE = 2048.0f;

/** Over what distance the bed comes the whole way up, once it has started. */
static const float LIFT_REACHES_OVER = 1048.0f;

/** Where a corner is left standing once the water over it has been taken away. */
static const float LIFT_LEAVES_IT_AT = 10.0f;

static float liftedTowardsTheSurface(const Transform *onto, const float *stands, const void *tile,
                                     int corner) {
    if (!underwater()->under) {
        return 0.0f;
    }

    int deep = groundTileCornerDepth(tile, corner);
    if (deep < 0) {
        return 0.0f;
    }

    float away = stands[0] * onto->row[0][3] + stands[1] * onto->row[1][3]
        + stands[2] * onto->row[2][3] + onto->row[3][3];

    const Projection *view = projection();
    float reached = (away - (view->far - LIFT_BEGINS_BEFORE_THE_EDGE)) / LIFT_REACHES_OVER;

    if (reached > 1.0f) {
        reached = 1.0f;
    }
    if (!(reached > 0.0f)) {
        return 0.0f;
    }

    return reached * (LIFT_LEAVES_IT_AT - (float) deep);
}

static void renderGroundTileWith(const void *ground, int x, int z, int smaller,
                                 const Transform *onto, const Projection *view,
                                 float acrossFromClip, float downFromClip,
                                 int tileSize, float tileUVOver, int isUnder, const FogCache *fc) {
    int corners = 0;
    const void *origTile = groundTile(ground, x, z, &corners);
    const void *tile = groundTileForDraw(origTile, &corners);

#ifndef SW3D_WASM
    if (ground != tallying) {
        if (tallying != NULL && tally.asked > 0) {
            tallied("");
        }
        tallying = ground;
    }
    tally.asked++;
    tallied(NULL);
    tileRedly = (groundTileWatered(tile) && switchedOff("SW3D_WATER_TILES"))
        || (groundTileWaterColour(tile) != 0 && switchedOff("SW3D_WATER_TILES_ANY"));
    tileAbove = !isUnder && switchedOff("SW3D_ABOVE_TILES");
    if (!isUnder && switchedOff("SW3D_NO_ABOVE_GROUND")) {
        return;
    }
    if (!groundTileWatered(tile)) {
        if (groundTileCarriesDepths(tile)) {
            driedTiles++;
        }
    } else if (isUnder) {
        wateredTiles++;
    } else {
        wateredAbove++;
    }
#endif

    if (tile == NULL) {
#ifndef SW3D_WASM
        tally.missing++;
#endif
        return;
    }

    if (!room((void **) &projected, &projectedRoom, corners, sizeof(Projected))) {
        return;
    }

    const unsigned char *shadow =
        groundTileShadow(ground, (void *) origTile, x, z, &shadowTexelShift);

    uint32_t shadeBuf[64];
    float underBuf[64];
    uint32_t *shade = corners <= 64 ? shadeBuf : calloc((size_t) corners, sizeof(uint32_t));
    if (shade == NULL) {
        return;
    }

#ifndef SW3D_WASM
    tileBeneath = isUnder && switchedOff("SW3D_BED_PAINT");
#endif

    waterOverTile = isUnder ? (uint32_t) groundTileWaterColour(tile) : 0;

    float *under = corners <= 64 ? underBuf : calloc((size_t) corners, sizeof(float));
    if (under == NULL) {
        if (shade != shadeBuf) free(shade);
        return;
    }

#ifdef __wasm_simd128__
    v128_t row0 = wasm_v128_load(onto->row[0]);
    v128_t row1 = wasm_v128_load(onto->row[1]);
    v128_t row2 = wasm_v128_load(onto->row[2]);
    v128_t row3 = wasm_v128_load(onto->row[3]);
#endif

    for (int corner = 0; corner < corners; corner++) {
        float stands[3];
        float localX;
        float localZ;
        groundTileCornerFloat(ground, tile, origTile, corner, tileSize, x, z,
                              stands, &localX, &localZ, &shade[corner]);
        if (isUnder) {
            under[corner] = groundTileCornerUnder(tile, corner);
            underSeen(under[corner]);
            stands[1] += liftedTowardsTheSurface(onto, stands, tile, corner);
        } else {
            under[corner] = 0.0f;
        }

#ifdef __wasm_simd128__
        v128_t pt = wasm_f32x4_add(
            wasm_f32x4_add(
                wasm_f32x4_add(
                    wasm_f32x4_mul(wasm_f32x4_splat(stands[0]), row0),
                    wasm_f32x4_mul(wasm_f32x4_splat(stands[1]), row1)),
                wasm_f32x4_mul(wasm_f32x4_splat(stands[2]), row2)),
            row3);
        float away = wasm_f32x4_extract_lane(pt, 3);
        v128_t div = wasm_f32x4_div(pt, wasm_f32x4_splat(away));
        float p2 = wasm_f32x4_extract_lane(pt, 2);

#ifndef SW3D_WASM
        if (away < tally.nearest) tally.nearest = away;
        if (away > tally.farthest) tally.farthest = away;
        if (away < view->near) tally.tooNear++;
        else if (away > view->far) tally.tooFar++;
#endif

        Projected *landed = &projected[corner];
        float depth = signedAs(wasm_f32x4_extract_lane(div, 2), p2);
        landed->depth = viewportDepth(view, depth);

#ifndef SW3D_WASM
        float faded = fadedWithCache(depth, fc);
        if (faded < tally.fadedLeast) tally.fadedLeast = faded;
        if (faded > tally.fadedMost) tally.fadedMost = faded;
#endif

        landed->visible = !beforeNear(view, p2, away, smaller);
        landed->away = away;
        landed->fade = 0.0f;

        if (landed->visible) {
            landed->x = wasm_f32x4_extract_lane(div, 0) + acrossFromClip;
            landed->y = wasm_f32x4_extract_lane(div, 1) + downFromClip;
            landed->fogFade = fadedWithCache(landed->depth, fc);
        }
#else
        float point[ROWS];
        for (int lane = 0; lane < ROWS; lane++) {
            point[lane] = stands[0] * onto->row[0][lane]
                + stands[1] * onto->row[1][lane]
                + stands[2] * onto->row[2][lane] + onto->row[3][lane];
        }
        float p0 = point[0];
        float p1 = point[1];
        float p2 = point[2];
        float away = point[3];

#ifndef SW3D_WASM
        if (away < tally.nearest) tally.nearest = away;
        if (away > tally.farthest) tally.farthest = away;
        if (away < view->near) tally.tooNear++;
        else if (away > view->far) tally.tooFar++;
#endif

        Projected *landed = &projected[corner];
        float depth = signedAs(p2 / away, p2);
        landed->depth = viewportDepth(view, depth);

#ifndef SW3D_WASM
        float faded = fadedWithCache(depth, fc);
        if (faded < tally.fadedLeast) tally.fadedLeast = faded;
        if (faded > tally.fadedMost) tally.fadedMost = faded;
#endif

        landed->visible = !beforeNear(view, p2, away, smaller);
        landed->away = away;
        landed->fade = 0.0f;

        if (landed->visible) {
            landed->x = p0 / away + acrossFromClip;
            landed->y = p1 / away + downFromClip;
            landed->fogFade = fadedWithCache(landed->depth, fc);
        }
#endif
    }

    for (int face = 0; face * 3 + 2 < corners; face++) {
        const Projected *a = &projected[face * 3];
        const Projected *b = &projected[face * 3 + 1];
        const Projected *c = &projected[face * 3 + 2];

#ifndef SW3D_WASM
        tally.faces++;
#endif

        if (groundTileFaceHollow(tile, face)) {
#ifndef SW3D_WASM
            tally.hollow++;
#endif
            continue;
        }

        if (!a->visible || !b->visible || !c->visible) {
#ifndef SW3D_WASM
            tally.behindTheEye++;
#endif
            continue;
        }

#ifndef SW3D_WASM
        faceTurned = 0;
#endif
        if (!facesTheEye(a, b, c)) {
#ifndef SW3D_WASM
            tally.turnedAway++;
            if (!switchedOff("SW3D_TURNED_PAINT")) {
                continue;
            }
            faceTurned = 1;
#else
            continue;
#endif
        }

#ifndef SW3D_WASM
        long laidBefore = pixelsLaid;
        long triedBefore = pixelsTried;
#endif

        int alone = groundTileFaceTexture(tile, face) == -1 && shadow == NULL;

        Corner walked[3];
        groundCornerAtFast(&walked[0], a, shade[face * 3], under[face * 3], waterOverTile, alone, fc);
        groundCornerAtFast(&walked[1], b, shade[face * 3 + 1], under[face * 3 + 1], waterOverTile, alone, fc);
        groundCornerAtFast(&walked[2], c, shade[face * 3 + 2], under[face * 3 + 2], waterOverTile, alone, fc);

        layTextureOnTile(ground, tile, face, tileSize, tileUVOver, x, z, shadow, walked);

#ifndef SW3D_WASM
        int decided = distanceDecides;
        if (switchedOff("SW3D_NO_GROUND_DEPTH")) {
            distanceDecides = 0;
        }
#endif

        fillTriangle(&walked[0], &walked[1], &walked[2]);

#ifndef SW3D_WASM
        distanceDecides = decided;
        if (pixelsLaid != laidBefore) {
            tally.drawn++;
            float reached = a->away > b->away ? a->away : b->away;
            if (c->away > reached) reached = c->away;
            if (reached > tally.laidFurthest) tally.laidFurthest = reached;
        } else if (pixelsTried == triedBefore) {
            tally.offPicture++;
        } else {
            tally.behind++;
        }
#endif
    }

    if (under != underBuf) free(under);
    if (shade != shadeBuf) free(shade);
}

void renderGroundTile(const void *ground, int x, int z, int smaller) {
    const void *camera = cameraMatrix();
    if (ground == NULL || camera == NULL || raster.pixels == NULL || raster.depths == NULL) {
        return;
    }

    Transform projector = pictureOf(smaller);
    if (smaller == THROUGH_THE_EYE) {
        biasGround583(groundDepthOffset(ground), &projector.row[2][2], &projector.row[3][2]);
    }
    Transform onto = after(matrixRows(camera), &projector);
    const Projection *view = projection();
    float acrossFromClip = view->centreX - (float) raster.clipLeft;
    float downFromClip = view->centreY - (float) raster.clipTop;
    int tileSize = groundTileSize(ground);
    float tileUVOver = (float) TEXTURE_EDGE / (float) tileSize;
    int isUnder = underwater()->under;
    FogCache fc;
    loadFogCache(&fc);

    drawingTile = 1;
    renderGroundTileWith(ground, x, z, smaller, &onto, view,
                         acrossFromClip, downFromClip, tileSize, tileUVOver, isUnder, &fc);

    texels = NULL;
    texelsBlend = 0;
    texelsSkipEmpty = 0;
    blended[0] = NULL;
    shadowTexels = NULL;
#ifndef SW3D_WASM
    tileRedly = 0;
    tileAbove = 0;
    tileBeneath = 0;
    faceTurned = 0;
    faceBare = 0;
    faceSeenThrough = 0;
#endif
    faceShows = WHOLLY_SOLID;
    waterOverTile = 0;
    drawingTile = 0;
}

void renderVisibleGroundTiles(const void *ground, int centerX, int centerZ, int radius,
                              int smaller, const uint8_t *visible, int span) {
    const void *camera = cameraMatrix();
    if (ground == NULL || visible == NULL || span <= 0 || camera == NULL
        || raster.pixels == NULL || raster.depths == NULL) {
        return;
    }

    int sizeX = groundSizeX(ground);
    int sizeZ = groundSizeZ(ground);
    Transform projector = pictureOf(smaller);
    Transform onto = after(matrixRows(camera), &projector);
    const Projection *view = projection();
    float acrossFromClip = view->centreX - (float) raster.clipLeft;
    float downFromClip = view->centreY - (float) raster.clipTop;
    int tileSize = groundTileSize(ground);
    float tileUVOver = (float) TEXTURE_EDGE / (float) tileSize;
    int isUnder = underwater()->under;
    FogCache fc;
    loadFogCache(&fc);

    drawingTile = 1;
    for (int dx = 0; dx < span; dx++) {
        int px = centerX + dx - radius;
        if (px < 0 || px >= sizeX) {
            continue;
        }
        const uint8_t *visRow = visible + (size_t) dx * (size_t) span;
        for (int dz = 0; dz < span; dz++) {
            if (!visRow[dz]) {
                continue;
            }
            int pz = centerZ + dz - radius;
            if (pz < 0 || pz >= sizeZ) {
                continue;
            }
            renderGroundTileWith(ground, px, pz, smaller, &onto, view,
                                 acrossFromClip, downFromClip, tileSize, tileUVOver, isUnder, &fc);
        }
    }

    texels = NULL;
    texelsBlend = 0;
    texelsSkipEmpty = 0;
    blended[0] = NULL;
    shadowTexels = NULL;
#ifndef SW3D_WASM
    tileRedly = 0;
    tileAbove = 0;
    tileBeneath = 0;
    faceTurned = 0;
    faceBare = 0;
    faceSeenThrough = 0;
#endif
    faceShows = WHOLLY_SOLID;
    waterOverTile = 0;
    drawingTile = 0;
}

/**
 * Draws one model, and answers where the client may click on it.
 *
 * The six numbers the client reads back are only written when the model has somewhere on the
 * screen to be clicked. The client clears the last of them before asking, so leaving them alone
 * is how it is told the model cannot be clicked at all.
 */
static void drawModelFor(JNIEnv *env, jlong model, jlong matrix, jintArray cylinder,
        int smaller) {
    jint answer[CYLINDER_PARTS];
    int wanted = cylinder != NULL && (*env)->GetArrayLength(env, cylinder) >= CYLINDER_PARTS;
    if (wanted) {
        (*env)->GetIntArrayRegion(env, cylinder, 0, CYLINDER_PARTS, answer);
    }

    renderModel((void *) (intptr_t) model, (const void *) (intptr_t) matrix,
        wanted ? answer : NULL, smaller);

    if (wanted) {
        (*env)->SetIntArrayRegion(env, cylinder, 0, CYLINDER_PARTS, answer);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Worker_drawModel(JNIEnv *env, jobject self, jlong worker, jlong model,
                                  jlong matrix, jintArray cylinder, jint flags) {
    (void) self;
    (void) worker;
    (void) flags;

    if (!switchedOff("SW3D_NO_MODELS")) {
        drawModelFor(env, model, matrix, cylinder, THROUGH_THE_EYE);
    }
}

/** 742 Java_a_wa passes model::render its model-to-world matrix by value in a float array. */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawModelMatrix(JNIEnv *env, jobject self, jlong worker, jlong model,
        jfloatArray matrix, jintArray cylinder, jint flags) {
    Sw3dMatrix transform;
    readSw3dMatrix(env, matrix, &transform);
    Java_sw3d_Worker_drawModel(env, self, worker, model, (jlong) (intptr_t) &transform, cylinder, flags);
}

/**
 * Draws one model through a picture taken from no particular place, that much smaller than the
 * one the eye sees.
 *
 * The client asks for this when a model belongs to the screen rather than to the world, and it
 * hands over a second number that the toolkit has never looked at.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawModelOrtho(JNIEnv *env, jobject self, jlong worker, jlong model,
                                 jlong matrix, jintArray cylinder, jint smaller, jint unused) {
    (void) self;
    (void) worker;
    (void) unused;

    if (!switchedOff("SW3D_NO_MODELS")) {
        drawModelFor(env, model, matrix, cylinder, smaller);
    }
}

/**
 * Draws one tile of the ground, every depth of it.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawTile(JNIEnv *env, jobject self, jlong worker, jlong ground,
                                 jint x, jint z) {
    (void) env;
    (void) self;
    (void) worker;

    if (!switchedOff("SW3D_NO_GROUND")) {
        renderGroundTile((const void *) (intptr_t) ground, x, z, THROUGH_THE_EYE);
    }
}

/**
 * Draws one tile of the ground from no particular place, which is how the client draws the world
 * in ortho mode. The distance the client names is how much smaller than the eye's picture it is.
 * Every corner is laid down, however near or far it stands.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawTileOrtho(JNIEnv *env, jobject self, jlong worker, jlong ground,
                                 jint x, jint z, jint depth) {
    (void) env;
    (void) self;
    (void) worker;

    if (!switchedOff("SW3D_NO_GROUND")) {
        renderGroundTile((const void *) (intptr_t) ground, x, z, depth);
    }
}

/*
 * Finding out whether a point on the screen lands on a model.
 *
 * The client asks this of every thing in the world under the mouse, several times a frame, so it
 * is two tests rather than one. The first projects the eight corners of the box the model sits in
 * and asks whether the point is inside what they cover. Only if it is, and only if the client
 * asked for more than a guess, is every face projected and asked in turn.
 *
 * A face is asked the same crude question as the box: whether the point is inside the rectangle
 * the face's three corners cover. That is not the same as being inside the face, so a point in
 * the corner of a long thin triangle picks it. That is what the toolkit does.
 */

/** How far out the box starts before any corner has been looked at. */
static const float OUTSIDE_EVERYTHING = 100000.0f;

enum { BOX_CORNERS = 8 };

/**
 * The matrix a model is put through when the client wants it flat rather than in perspective.
 *
 * Distance no longer makes a thing smaller, so the field is divided by the zoom the client asks
 * for instead, and the fourth place comes out as one for every point.
 */
static Transform flatMatrix(int zoom) {
    const Projection *view = projection();
    float range = view->far - view->near;
    float invZoom = 1.0f / (float) zoom;

    Transform matrix;
    memset(&matrix, 0, sizeof matrix);
    matrix.row[0][0] = view->scaleX * invZoom;
    matrix.row[1][1] = view->scaleY * invZoom;
    matrix.row[2][2] = 1.0f / range;
    matrix.row[3][2] = (-1.0f / range) * view->near;
    matrix.row[3][3] = 1.0f;
    return matrix;
}

/**
 * Where one point of the model lands, as three places across, down and away from the eye.
 */
static void placeOnScreen(const Transform *onto, const Projection *view,
                          float x, float y, float z, float *into) {
    float point[ROWS];
    for (int lane = 0; lane < ROWS; lane++) {
        point[lane] = x * onto->row[0][lane] + y * onto->row[1][lane]
            + z * onto->row[2][lane] + onto->row[3][lane];
    }

    float away = point[3];
    into[0] = point[0] / away + view->centreX;
    into[1] = point[1] / away + view->centreY;
    into[2] = signedAs(point[2] / away, point[2]);
}

/** Whether all three of a face's corners sit past the point along one axis. */
static int allPast(float first, float second, float third, float mark) {
    return first > mark && second > mark && third > mark;
}

/** Whether all three of a face's corners sit short of the point along one axis. */
static int allShort(float first, float second, float third, float mark) {
    return mark > first && mark > second && mark > third;
}

/**
 * The matrix everything in the model is put through, which is the one the client gave, then the
 * camera, then the opening out of the picture.
 */
static int lookThrough(const void *matrix, int zoom, Transform *into) {
    const void *camera = cameraMatrix();

    Transform combined;
    if (camera == NULL) {
        memcpy(&combined, matrix, sizeof(Transform));
    } else {
        matrixCompose(matrix, camera, &combined);
    }

    Transform projector = zoom < 0 ? projectionMatrix() : flatMatrix(zoom);
    *into = after(&combined.row[0][0], &projector);
    return 1;
}

/**
 * Whether the point is inside what the eight corners of the model's box cover.
 *
 * A corner behind the near plane is left out. If every one of them is, the model is behind the
 * eye and nothing is picked.
 */
static int insideTheBox(void *model, const Transform *onto, const Projection *view,
                        int x, int y) {
    int bounds[6];
    modelBounds(model, bounds);

    float least[3] = {(float) bounds[0], (float) bounds[2], (float) bounds[4]};
    float most[3] = {(float) bounds[1], (float) bounds[3], (float) bounds[5]};

    float leastAcross = OUTSIDE_EVERYTHING;
    float mostAcross = -OUTSIDE_EVERYTHING;
    float leastDown = OUTSIDE_EVERYTHING;
    float mostDown = -OUTSIDE_EVERYTHING;
    int anyInFront = 0;

    for (int corner = 0; corner < BOX_CORNERS; corner++) {
        float landed[3];
        placeOnScreen(onto, view,
            (corner & 0x1) == 0 ? least[0] : most[0],
            (corner & 0x2) == 0 ? least[1] : most[1],
            (corner & 0x4) == 0 ? least[2] : most[2],
            landed);

        if (landed[2] < 0.0f) {
            continue;
        }

        anyInFront = 1;
        leastAcross = fminf(landed[0], leastAcross);
        mostAcross = fmaxf(landed[0], mostAcross);
        leastDown = fminf(landed[1], leastDown);
        mostDown = fmaxf(landed[1], mostDown);
    }

    if (!anyInFront) {
        return 0;
    }

    float across = (float) x;
    float down = (float) y;

    return across > leastAcross && mostAcross > across
        && down > leastDown && mostDown > down;
}

/**
 * Whether any face of the model covers the point.
 */
static int onAnyFace(void *model, const Transform *onto, const Projection *view, int x, int y) {
    int vertices = modelVertexCount(model);
    int faces = modelFaceCount(model);
    const float *held = modelVertices(model);
    const short *faceA = modelFaceA(model);
    const short *faceB = modelFaceB(model);
    const short *faceC = modelFaceC(model);
    if (vertices <= 0 || faces <= 0 || held == NULL || faceA == NULL || faceB == NULL || faceC == NULL) {
        return 0;
    }

    float landedBuf[256 * 3];
    float *landed = vertices <= 256 ? landedBuf : calloc((size_t) vertices * 3, sizeof(float));
    if (landed == NULL) {
        return 0;
    }

    for (int vertex = 0; vertex < vertices; vertex++) {
        placeOnScreen(onto, view,
            held[(size_t) vertex * MODEL_VERTEX_STRIDE],
            held[(size_t) vertex * MODEL_VERTEX_STRIDE + 1],
            held[(size_t) vertex * MODEL_VERTEX_STRIDE + 2],
            landed + (size_t) vertex * 3);
    }

    float across = (float) x;
    float down = (float) y;
    int found = 0;

    for (int face = 0; face < faces && !found; face++) {
        if (modelFaceShading(model, face) == HIDDEN_AT_A_JOIN) {
            continue;
        }
        int aIdx = (unsigned short) faceA[face];
        int bIdx = (unsigned short) faceB[face];
        int cIdx = (unsigned short) faceC[face];
        if (aIdx >= vertices || bIdx >= vertices || cIdx >= vertices) {
            continue;
        }
        const float *a = landed + (size_t) aIdx * 3;
        const float *b = landed + (size_t) bIdx * 3;
        const float *c = landed + (size_t) cIdx * 3;

        /*
         * The third corner is not asked whether it is in front of the eye. Only the first two
         * are, which is what the toolkit does.
         */
        if (a[2] < 0.0f || b[2] < 0.0f) {
            continue;
        }

        float minX = fminf(a[0], fminf(b[0], c[0]));
        float maxX = fmaxf(a[0], fmaxf(b[0], c[0]));
        float minY = fminf(a[1], fminf(b[1], c[1]));
        float maxY = fmaxf(a[1], fmaxf(b[1], c[1]));
        found = across >= minX && across <= maxX && down >= minY && down <= maxY;
    }

    if (landed != landedBuf) {
        free(landed);
    }
    return found;
}

/**
 * Whether a point on the screen lands on the model.
 */
static int pointOnModel(void *model, const void *matrix, int x, int y, int quick, int zoom) {
    if (model == NULL || matrix == NULL || modelFaceCount(model) == 0) {
        return 0;
    }

    Transform onto;
    if (!lookThrough(matrix, zoom, &onto)) {
        return 0;
    }

    const Projection *view = projection();
    if (!insideTheBox(model, &onto, view, x, y)) {
        return 0;
    }

    return quick || onAnyFace(model, &onto, view, x, y);
}

/**
 * Whether a point on the screen lands on the model, seen in perspective.
 */
JNIEXPORT jboolean JNICALL Java_sw3d_Worker_pickModel(JNIEnv *env, jobject self, jlong worker, jlong model,
                                     jint x, jint y, jlong matrix, jboolean quick) {
    (void) env;
    (void) self;
    (void) worker;

    return pointOnModel((void *) (intptr_t) model, (const void *) (intptr_t) matrix,
        x, y, quick == JNI_TRUE, -1) ? JNI_TRUE : JNI_FALSE;
}

/** 742 Java_a_ya supplies model::pixelat with the same matrix as a draw. */
JNIEXPORT jboolean JNICALL Java_sw3d_Worker_pickModelMatrix(JNIEnv *env, jobject self, jlong worker, jlong model,
        jint x, jint y, jfloatArray matrix, jboolean quick) {
    Sw3dMatrix transform;
    readSw3dMatrix(env, matrix, &transform);
    return Java_sw3d_Worker_pickModel(env, self, worker, model, x, y, (jlong) (intptr_t) &transform, quick);
}

/**
 * Whether a point on the screen lands on the model, seen flat at the zoom the client gives.
 */
JNIEXPORT jboolean JNICALL Java_sw3d_Worker_pickModelOrtho(JNIEnv *env, jobject self, jlong worker, jlong model,
                                     jint x, jint y, jlong matrix, jboolean quick, jint zoom) {
    (void) env;
    (void) self;
    (void) worker;

    return pointOnModel((void *) (intptr_t) model, (const void *) (intptr_t) matrix,
        x, y, quick == JNI_TRUE, zoom) ? JNI_TRUE : JNI_FALSE;
}

/*
 * Whether a line in the world is worth drawing.
 *
 * The client asks this of an upright line at every corner of the ground it is about to draw, and
 * from the answers works out which tiles can be left out altogether. The answer is not yes or no
 * but which edge of the picture both ends of the line fell outside, so that a tile is only left
 * out when all four of its corners fell outside the same one.
 */

enum {
    PAST_THE_LEFT = 0x1,
    PAST_THE_RIGHT = 0x2,
    ABOVE_THE_TOP = 0x4,
    BELOW_THE_BOTTOM = 0x8,
    NEARER_THAN_THE_NEAR = 0x10,
    FURTHER_THAN_THE_FAR = 0x20
};

/** How near the eye a point is allowed to come before it is held there. */
static const float NEAREST = 1.0f;

/**
 * One place of a point put through the camera, which is the only matrix this is measured in.
 */
static float throughCamera(const float *camera, int lane, float x, float y, float z) {
    return x * camera[lane] + y * camera[ROWS + lane] + z * camera[2 * ROWS + lane]
        + camera[3 * ROWS + lane];
}

/**
 * Which edges of the picture both ends of the line fell outside.
 *
 * A zoom of less than nothing asks for the line in perspective, where how far away a point is
 * decides how far from the middle it lands. Anything else divides by the zoom instead.
 */
static int clipPointCode(const float *camera, const Projection *view,
                         float x, float y, float z, int hasZoom, float zoomVal) {
    float away = throughCamera(camera, 2, x, y, z);
    float clamped = away < NEAREST ? NEAREST : away;
    float over = hasZoom ? zoomVal : clamped;
    float across = throughCamera(camera, 0, x, y, z) * view->scaleX / over;
    float down = throughCamera(camera, 1, x, y, z) * view->scaleY / over;

    float leftEdge = (float) raster.clipLeft - view->centreX;
    float rightEdge = (float) raster.clipRight - view->centreX;
    float topEdge = (float) raster.clipTop - view->centreY;
    float bottomEdge = (float) raster.clipBottom - view->centreY;

    int code = 0;
    if (!(across >= leftEdge)) {
        code |= PAST_THE_LEFT;
    }
    if (across > rightEdge) {
        code |= PAST_THE_RIGHT;
    }
    if (!(down >= topEdge)) {
        code |= ABOVE_THE_TOP;
    }
    if (down > bottomEdge) {
        code |= BELOW_THE_BOTTOM;
    }
    if (clamped < view->near) {
        code |= NEARER_THAN_THE_NEAR;
    }
    if (clamped > view->far) {
        code |= FURTHER_THAN_THE_FAR;
    }
    return code;
}

static int lineOffScreen(int x1, int y1, int z1, int x2, int y2, int z2, int hasZoom, int zoom) {
    const void *held = cameraMatrix();
    if (held == NULL) {
        return 0;
    }

    const float *camera = matrixRows(held);
    const Projection *view = projection();
    float zf = (float) zoom;

    return clipPointCode(camera, view, (float) x1, (float) y1, (float) z1, hasZoom, zf)
        & clipPointCode(camera, view, (float) x2, (float) y2, (float) z2, hasZoom, zf);
}

JNIEXPORT jint JNICALL Java_sw3d_Toolkit_clipSegment(JNIEnv *env, jobject self, jint x1, jint y1, jint z1,
                                   jint x2, jint y2, jint z2) {
    (void) env;
    (void) self;

    return lineOffScreen(x1, y1, z1, x2, y2, z2, 0, 0);
}

JNIEXPORT jint JNICALL Java_sw3d_Toolkit_clipSegmentOrtho(JNIEnv *env, jobject self, jint x1, jint y1, jint z1,
                                  jint x2, jint y2, jint z2, jint zoom) {
    (void) env;
    (void) self;

    return lineOffScreen(x1, y1, z1, x2, y2, z2, 1, zoom);
}

/**
 * How far a step along a line is kept: sixteen places, and one more for the halving.
 */
enum { LINE_PLACES = 16, LINE_HALF_PLACES = 17 };

/** A corner of a shape laid flat on the picture, which nothing behind it can cover. */
static Corner flatCorner(int x, int y, uint32_t colour) {
    Projected landed;
    landed.x = (float) x;
    landed.y = (float) y;
    landed.depth = 0.0f;
    landed.fade = 0.0f;
    landed.fogFade = fadedByDistance(0.0f);
    landed.visible = 1;

    Corner out;
    cornerAt(&out, &landed, colour, 1);
    return out;
}

/**
 * Draws a line with a width to it, as two triangles rather than as a walk.
 *
 * The line is turned into a four cornered shape by stepping away from it to either side. The
 * step is the line's own step with the two parts swapped and one of them turned round, which is
 * the direction across the line, and which of the two is turned round depends on which way the
 * line leans. It is then taken out to half the width that was asked for.
 *
 * The two sides are not the same. One is half the width rounded down and the other is half the
 * width with one added first, so a width that does not halve evenly puts the extra pixel on the
 * same side every time.
 *
 * Nothing about this reads or writes how far away a pixel is, so a thick line covers whatever it
 * is drawn over and does not stop anything drawn afterwards.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawWideLine(JNIEnv *env, jobject self, jlong worker, jobject surface,
                                  jint x1, jint y1, jint x2, jint y2, jint colour, jint width,
                                  jint mode) {
    (void) env;
    (void) self;
    (void) worker;
    (void) surface;
    (void) mode;

    if (raster.pixels == NULL) {
        return;
    }

    int across = x2 - x1;
    int down = y2 - y1;

    int longest = abs(down);
    if (abs(across) >= abs(down)) {
        if (across == 0) {
            return;
        }

        longest = abs(across);
    }

    int alongX = (int) ((uint32_t) across << LINE_PLACES) / longest;
    int alongY = (int) ((uint32_t) down << LINE_PLACES) / longest;

    int outX;
    int outY;
    if (alongX >= alongY) {
        outX = alongY;
        outY = -alongX;
    } else {
        outX = -alongY;
        outY = alongX;
    }

    int wideX = (int) ((uint32_t) outX * (uint32_t) width);
    int wideY = (int) ((uint32_t) outY * (uint32_t) width);

    int oneSideX = wideX >> LINE_HALF_PLACES;
    int oneSideY = wideY >> LINE_HALF_PLACES;
    int otherSideX = (wideX + 1) >> LINE_HALF_PLACES;
    int otherSideY = (wideY + 1) >> LINE_HALF_PLACES;

    int left = x1 - raster.clipLeft;
    int top = y1 - raster.clipTop;
    int right = left + across;
    int bottom = top + down;

    uint32_t paint = 0xFF000000u | ((uint32_t) colour & 0xFFFFFFu);
    Corner start = flatCorner(left + oneSideX, top + oneSideY, paint);
    Corner behind = flatCorner(left - otherSideX, top - otherSideY, paint);
    Corner ahead = flatCorner(right - otherSideX, bottom - otherSideY, paint);
    Corner end = flatCorner(right + oneSideX, bottom + oneSideY, paint);

    distanceDecides = 0;
    fillTriangle(&start, &behind, &ahead);
    fillTriangle(&start, &ahead, &end);
    distanceDecides = 1;
}

/**
 * Answers where every vertex the client hangs a particle off has ended up.
 *
 * Three whole numbers come back for each one, in the order the model keeps them: the three
 * corners of every emitter first and then the single vertex of every effector. Each goes through
 * the matrix as it stands and is cut to a whole number rather than rounded, so a particle sits
 * where its vertex sits and not half a unit past it.
 *
 * The client gives an array it has already made. Nothing here checks that it is long enough.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_transformParticleVertices(JNIEnv *env, jobject self, jlong worker, jlong model,
                                 jintArray into, jlong matrix) {
    (void) self;
    (void) worker;

    void *held = (void *) (intptr_t) model;
    const void *rows = matrix == 0 ? NULL : matrixRows((const void *) (intptr_t) matrix);
    if (held == NULL || rows == NULL || into == NULL) {
        return;
    }

    int wanted = modelParticleCount(held);
    const int *vertices = modelParticleVertices(held);
    if (wanted <= 0 || vertices == NULL) {
        return;
    }

    const float *places = modelVertices(held);
    int vCount = modelVertexCount(held);
    int outLen = (int) (*env)->GetArrayLength(env, into);
    if (places == NULL || vCount <= 0) {
        return;
    }
    const float *rowsOf = rows;

    for (int which = 0; which < wanted; which++) {
        if ((which + 1) * 3 > outLen) {
            break;
        }
        int vIdx = vertices[which];
        jint landed[3] = {0, 0, 0};
        if (vIdx >= 0 && vIdx < vCount) {
            const float *at = &places[(size_t) vIdx * MODEL_VERTEX_STRIDE];
            for (int lane = 0; lane < 3; lane++) {
                landed[lane] = (jint) (at[0] * rowsOf[lane]
                    + at[1] * rowsOf[4 + lane]
                    + at[2] * rowsOf[8 + lane]
                    + rowsOf[12 + lane]);
            }
        }

        (*env)->SetIntArrayRegion(env, into, which * 3, 3, landed);
    }
}

/** 742 Java_a_J passes model::getpslocations a Matrix4f array and writes into the caller's int array. */
JNIEXPORT void JNICALL Java_sw3d_Worker_transformParticleVerticesMatrix(JNIEnv *env, jobject self, jlong worker,
        jlong model, jintArray into, jfloatArray matrix) {
    Sw3dMatrix transform;
    readSw3dMatrix(env, matrix, &transform);
    Java_sw3d_Worker_transformParticleVertices(env, self, worker, model, into, (jlong) (intptr_t) &transform);
}

/*
 * Particles.
 *
 * The client hands the whole cloud over at once: three whole numbers for where each one is, one
 * for its colour, one for how big it is, and the texture it wears. Each is a single point put
 * through the camera and the picture, and what is drawn at that point is a filled circle when it
 * wears no texture and a square of that texture when it does.
 */

/**
 * How many places of a fraction the client keeps a particle's position and size in. The two are
 * not the same: a position carries twelve and a size eleven.
 */
enum { PLACE_PLACES = 12, SIZE_PLACES = 11 };

/** How a particle is laid over what is already there, which is the only way the toolkit puts one. */
enum { PARTICLE_BLEND = BLEND_ALPHA };

/**
 * The processor's approximate reciprocal, which is what the toolkit divides a particle by rather
 * than taking a true reciprocal. It carries about twelve bits, so a particle lands a pixel to one
 * side of where an exact divide would put it often enough to matter.
 */
static float roughReciprocal(float value) {
    return approximateReciprocal(value);
}

/** A float cut to a whole number the way the processor does it, to the nearest and ties to even. */
static int nearestWhole(float value) {
    return (int) nearbyintf(value);
}

/**
 * Whether a particle landed somewhere worth drawing.
 *
 * The three that matter are cut to whole numbers first, and to what a short holds, so a particle
 * a long way off the side is measured at the end of the range rather than wherever the arithmetic
 * took it. The edges are the whole buffer rather than what may be drawn on, and both ends count
 * as inside.
 */
static int particleIsOn(float across, float down, float depth, float pw) {
    int x = nearestWhole(across);
    int y = nearestWhole(down);
    int z = nearestWhole(depth);
    int w = nearestWhole(pw);

    x = x > 32767 ? 32767 : (x < -32768 ? -32768 : x);
    y = y > 32767 ? 32767 : (y < -32768 ? -32768 : y);
    z = z > 32767 ? 32767 : (z < -32768 ? -32768 : z);
    w = w > 32767 ? 32767 : (w < -32768 ? -32768 : w);

    return x >= 0 && x <= (raster.clipRight - raster.clipLeft)
        && y >= 0 && y <= (raster.clipBottom - raster.clipTop)
        && z >= 0 && w > 0;
}

/**
 * How far away a particle is, as the toolkit this replaces hands it to the circle it draws.
 *
 * The circle takes a whole number and turns it into a distance. The particles hand it the bits of
 * the distance they worked out instead of the number, so what the circle makes of it is a distance
 * far beyond anything the scene holds, and the particle is kept out by whatever was drawn first.
 *
 * That is a mistake in the toolkit, and it is what the toolkit does, so it is what this does. A
 * particle drawn any other way would be a particle the client never sees.
 */
static float depthAsTheToolkitPassesIt(float depth) {
    int32_t bits;
    memcpy(&bits, &depth, sizeof(bits));
    return (float) bits;
}

/* drawParticles' copies of the client's particle arrays, grown as needed and kept between draws. */
static int *particlePlaces;
static int *particleColours;
static int *particleSizes;
static short *particleTextures;
static int particleCapacity;

/* Room for `count` particles in the kept buffers: 0 if memory ran out. */
static int reserveParticles(int count) {
    if (count <= particleCapacity) {
        return 1;
    }
    int *places = realloc(particlePlaces, (size_t) count * 3 * sizeof(int));
    if (places == NULL) {
        return 0;
    }
    particlePlaces = places;
    int *colours = realloc(particleColours, (size_t) count * sizeof(int));
    if (colours == NULL) {
        return 0;
    }
    particleColours = colours;
    int *sizes = realloc(particleSizes, (size_t) count * sizeof(int));
    if (sizes == NULL) {
        return 0;
    }
    particleSizes = sizes;
    short *textures = realloc(particleTextures, (size_t) count * sizeof(short));
    if (textures == NULL) {
        return 0;
    }
    particleTextures = textures;
    particleCapacity = count;
    return 1;
}

/**
 * Draws a cloud of particles, each one a point the client has already worked out where to put.
 *
 * The toolkit the client passes alongside the worker is not looked at, because there is only ever
 * the one and the toolkit reaches it without being told.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawParticles(JNIEnv *env, jobject self, jlong worker, jobject toolkit,
                                 jintArray placesArray, jintArray coloursArray,
                                 jintArray sizesArray, jshortArray texturesArray, jint count) {
    (void) self;
    (void) worker;
    (void) toolkit;

    if (placesArray == NULL || coloursArray == NULL || sizesArray == NULL
        || texturesArray == NULL || count <= 0 || raster.pixels == NULL) {
        return;
    }

    int *places = NULL;
    int *colours = NULL;
    int *sizes = NULL;
    short *textures = NULL;
    int kept = 0;

    /* The client passes scratch arrays far longer than the particles drawn, and JNI here copies a
     * whole array for GetPrimitiveArrayCritical, so only the first `count` of each are copied, into
     * buffers kept between draws. */
    if ((int) (*env)->GetArrayLength(env, placesArray) >= count * 3
        && (int) (*env)->GetArrayLength(env, coloursArray) >= count
        && (int) (*env)->GetArrayLength(env, sizesArray) >= count
        && (int) (*env)->GetArrayLength(env, texturesArray) >= count
        && reserveParticles(count)) {
        places = particlePlaces;
        colours = particleColours;
        sizes = particleSizes;
        textures = particleTextures;
        (*env)->GetIntArrayRegion(env, placesArray, 0, count * 3, (jint *) places);
        (*env)->GetIntArrayRegion(env, coloursArray, 0, count, (jint *) colours);
        (*env)->GetIntArrayRegion(env, sizesArray, 0, count, (jint *) sizes);
        (*env)->GetShortArrayRegion(env, texturesArray, 0, count, (jshort *) textures);
        kept = 1;
    }

    if (!kept) {
        places = calloc((size_t) count * 3, sizeof(int));
        colours = calloc((size_t) count, sizeof(int));
        sizes = calloc((size_t) count, sizeof(int));
        textures = calloc((size_t) count, sizeof(short));
        if (places != NULL && colours != NULL && sizes != NULL && textures != NULL) {
            (*env)->GetIntArrayRegion(env, placesArray, 0, count * 3, (jint *) places);
            (*env)->GetIntArrayRegion(env, coloursArray, 0, count, (jint *) colours);
            (*env)->GetIntArrayRegion(env, sizesArray, 0, count, (jint *) sizes);
            (*env)->GetShortArrayRegion(env, texturesArray, 0, count, (jshort *) textures);
        }
    }

    if (places != NULL && colours != NULL && sizes != NULL && textures != NULL) {
        const Projection *view = projection();
        const void *camera = cameraMatrix();

        Transform projector = projectionMatrix();
        Transform onto = camera == NULL ? projector : after(matrixRows(camera), &projector);
        float acrossFromClip = view->centreX - (float) raster.clipLeft;
        float downFromClip = view->centreY - (float) raster.clipTop;

        for (int which = 0; which < count; which++) {
            float x = (float) (places[which * 3] >> PLACE_PLACES);
            float y = (float) (places[which * 3 + 1] >> PLACE_PLACES);
            float z = (float) (places[which * 3 + 2] >> PLACE_PLACES);

            float point[ROWS];
            for (int lane = 0; lane < ROWS; lane++) {
                point[lane] = x * onto.row[0][lane] + y * onto.row[1][lane]
                    + z * onto.row[2][lane] + onto.row[3][lane];
            }

            if (!(point[3] > 0.0f)) {
                continue;
            }

            float nearness = roughReciprocal(point[3]);
            float across = point[0] * nearness + acrossFromClip;
            float down = point[1] * nearness + downFromClip;
            float depth = signedAs(point[2] * nearness, point[2]);
            float pw = point[3] * nearness;

            if (!particleIsOn(across, down, depth, pw)) {
                continue;
            }
            depth = viewportDepth(view, depth);

            int wide = nearestWhole((float) (sizes[which] >> SIZE_PLACES)
                * view->scaleX * nearness);
            if (wide <= 0) {
                continue;
            }

            int radius = wide >> 1;

            const Texture *worn = textures[which] == -1
                ? NULL : textureFor((unsigned short) textures[which]);

            if (worn == NULL) {
                fillCircle((int) across, (int) down, depthAsTheToolkitPassesIt(depth), radius,
                    (uint32_t) colours[which], PARTICLE_BLEND);
                continue;
            }

            drawTextureOverRect(texturePixels(worn),
                (int) across - radius, (int) down - radius, wide + 1, wide + 1,
                depth, OP_MULTIPLY, colours[which], PARTICLE_BLEND,
                1);
        }
    }

    if (!kept) {
        free(places);
        free(colours);
        free(sizes);
        free(textures);
    }
}

/**
 * What the size of a tile on the plan is held out of.
 *
 * The client asks for the plan at a size it gives in two hundred and fifty sixths of a pixel, so
 * that a map can be drawn at less than one pixel to the tile without the size being nothing.
 */
enum { PLAN_SHIFT = 8, PLAN_WHOLE = 1 << PLAN_SHIFT };

/**
 * What one corner of a tile looks like from straight above.
 */
/**
 * Says once for each texture what the map is actually drawn in, when the client is started with
 * SW3D_PLAN_PICK set.
 *
 * What a corner was chosen to stand for is one thing; what comes out the far end of the lighting
 * and reaches the picture is another, and only the second is what anyone sees.
 */
static void planDrawn(const void *tile, int corner, uint32_t colour, int kept) {
#ifdef SW3D_WASM
    (void) tile; (void) corner; (void) colour; (void) kept;
    return;
#else
    static int listening = -1;
    if (listening == -1) {
        listening = switchedOff("SW3D_PLAN_PICK");
    }

    if (!listening) {
        return;
    }

    enum { KEPT = 40 };
    static int seen[KEPT];
    static int count;

    int worn = groundTileFaceTexture(tile, corner / 3);
    for (int at = 0; at < count; at++) {
        if (seen[at] == worn) {
            return;
        }
    }

    if (count >= KEPT) {
        return;
    }

    seen[count] = worn;
    count++;

    fprintf(stderr, "sw3d plan: texture %d is drawn on the map as %06x, and the tile %s\n",
            worn, colour & 0xFFFFFF, kept ? "kept a colour for it" : "kept none");
#endif
}

static Corner planCorner(const void *tile, int corner, float across, float down, float width,
                         int size) {
    int alongX;
    int alongZ;
    uint32_t colour;
    groundTilePlanCorner(tile, corner, &alongX, &alongZ, &colour);

    int kept = groundTilePlanColour(tile, corner, &colour);
    planDrawn(tile, corner, colour, kept);

    /*
     * Every corner the map draws painted, so that what the map draws can be told from what it
     * leaves alone. Anything not painted was never drawn, and what shows there is whatever the
     * map was cleared to.
     */
    if (switchedOff("SW3D_PLAN_PAINT")) {
        colour = 0xFF00FF;
    }

    float x = across + (float) alongX * width / (float) size;
    float y = down - (float) alongZ * width / (float) size;

    return flatCorner((int) x, (int) y, colour);
}

/**
 * Draws one tile of the ground as it looks from straight above.
 */
static void renderTilePlan(const void *ground, const void *tile, float across, float down,
                           float width) {
    int size = groundTileSize(ground);

    /*
     * Every face is drawn on the map, a face the floor opens through as well. Such a face has no
     * colour of its own, and the map draws it in the near black grey that nothing lit comes to,
     * which is how the toolkit does it.
     */
    for (int face = 0; face < groundTileFaces(tile); face++) {
        Corner c0 = planCorner(tile, face * 3, across, down, width, size);
        Corner c1 = planCorner(tile, face * 3 + 1, across, down, width, size);
        Corner c2 = planCorner(tile, face * 3 + 2, across, down, width, size);
        fillTriangle(&c0, &c1, &c2);
    }
}

/**
 * Draws a patch of the ground as it looks from straight above, which is the map.
 *
 * The ground runs left to right across the picture and bottom to top up it, so the first row is
 * drawn at the bottom and each one after it a tile higher. The client says which tiles are worth
 * drawing, one row of flags per row of tiles, because most of the world is behind something.
 *
 * Nothing here reads or writes how far away a pixel is. A tile drawn later covers one drawn
 * earlier, which is what putting the rows in this order is for.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_drawMap(JNIEnv *env, jobject self, jlong worker, jlong ground,
                                  jint originAcross, jint originDown, jint size,
                                  jint fromX, jint fromZ, jint toX, jint toZ,
                                  jobjectArray visible) {
    (void) self;
    (void) worker;

    const void *held = (const void *) (intptr_t) ground;
    if (held == NULL || raster.pixels == NULL) {
        return;
    }

    int step = size >> PLAN_SHIFT;
    if (step == 0) {
        return;
    }
    float width = (float) step;

    /*
     * Where the bottom row of the plan sits, which is as far below the top as the rows reach.
     * It is rounded towards nothing rather than downwards, so a patch drawn back to front sits
     * where the same patch drawn the right way round does.
     */
    float bottom = (float) originDown + (float) ((toZ - fromZ) * size / PLAN_WHOLE);

    distanceDecides = 0;
    drawingTile = 1;

    for (int x = fromX; x < toX; x++) {
        float across = (float) originAcross + width * (float) (x - fromX);

        jbooleanArray row = visible == NULL
            ? NULL
            : (jbooleanArray) (*env)->GetObjectArrayElement(env, visible, x - fromX);

        if (row != NULL) {
            jboolean *flags = (*env)->GetBooleanArrayElements(env, row, NULL);
            float down = bottom;

            for (int z = fromZ; z < toZ; z++) {
                int corners;
                const void *tile = groundTile(held, x, z, &corners);

                if (flags != NULL && flags[z - fromZ] && tile != NULL) {
                    renderTilePlan(held, tile, across, down, width);
                }

                down -= width;
            }

            if (flags != NULL) {
                (*env)->ReleaseBooleanArrayElements(env, row, flags, JNI_ABORT);
            }
            (*env)->DeleteLocalRef(env, row);
        }
    }

    drawingTile = 0;
    distanceDecides = 1;
}

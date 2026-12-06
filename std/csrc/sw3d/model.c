/*
 * Models, and putting their faces on the buffer.
 *
 * A model is uploaded once, as a copy of every array the client's mesh holds, and then drawn many
 * times through whatever matrix it is handed. The upload works out the bounds as it goes, because
 * the client asks for them and because the renderer needs the cylinder radius to decide whether a
 * model is worth projecting at all.
 */

#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "sw3d.h"

/**
 * What is added to a radius before it is cut to a whole number, which takes it to the next whole
 * number for all but the hundredth of values that land just above one.
 */
static const float ROUNDING = 0.99f;

/** What the client passes to leave an axis the size it already is. */
enum { FULL = 128 };

/**
 * What a model has to have been built to allow before the client may ask for it.
 *
 * A model is built with room for only the things the client says it will do to it, so asking for
 * anything else is a mistake in the client rather than something to be quietly allowed. The
 * toolkit throws, and so does this.
 */
enum {
    MAY_CHANGE_X = 0x1,
    MAY_CHANGE_Y = 0x2,
    MAY_CHANGE_Z = 0x4,
    MAY_TURN_NORMALS = 0x8,
    MAY_MIRROR = 0x10,
    MAY_RECOLOUR = 0x4000,
    MAY_CHANGE_ALPHA = 0x100,
    MAY_TURN_NORMALS_WHILE_ANIMATING = 0x200,
    MAY_RETEXTURE = 0x8000,
    MAY_SHARE_LIGHT = 0x10000,
    MAY_TINT = 0x80000
};

/**
 * The functions that let a copy change something the light depends on.
 *
 * A copy given any of them starts without the light its original was wearing, because the first
 * thing the client does with such a copy is the very thing that would have thrown it away.
 */
enum { MAY_CHANGE_THE_LIGHT = 0x17218 };

/**
 * The functions that move the direction a vertex or a face is shaded by, rather than working it
 * out again. A copy given any of them needs directions of its own.
 */
enum { MAY_CHANGE_THE_DIRECTIONS = MAY_TURN_NORMALS | MAY_MIRROR | MAY_TURN_NORMALS_WHILE_ANIMATING };


/**
 * What a model has to have been built to draw, as the bits the client passed for its features.
 *
 * Only one of them is read here: a model whose faces are shaded needs the direction each vertex
 * faces, and that has to be worked out again every time a vertex moves.
 */
enum { NEEDS_NORMALS = 0x10 };

/**
 * The feature the client asks for when the player has turned textures off. It reaches the toolkit
 * as one of the features a model is built with, so what it comes to is settled per model.
 */
enum { TEXTURES_TURNED_OFF = 0x40 };

/**
 * The three turns about the upright axis that are whole quarters of a circle, which are done by
 * swapping two places over rather than through the table.
 */
enum {
    QUARTER = 0x1000,
    HALF = 0x2000,
    THREE_QUARTERS = 0x3000
};

/** Which of the four floats of a vertex hold which axis. */
enum { ACROSS = 0, UPRIGHT = 1, AWAY = 2 };

static const float OVER_FULL = 1.0f / (float) FULL;

/** How many floats a vertex takes, which is one more than it needs so that four fit a register. */
enum { VERTEX_STRIDE = 4 };

/**
 * What an animation does to the vertices of the group it names.
 *
 * The three that move particles and the one that fades a face are not here. Particles are not
 * built yet, and fading needs the faces gathered by label, which is built from what working out
 * the texture coordinates leaves behind.
 */
enum {
    PIVOT_AT = 0,
    MOVE_BY = 1,
    TURN_BY = 2,
    STRETCH_BY = 3
};

/** What the client counts a full stretch as, where a hundred and twenty eight leaves an axis be. */
static const float OVER_STRETCH = 1.0f / 128.0f;

/**
 * Whether a turn is applied about the across axis before the into-the-picture one, which is the
 * low bit of the number the client passes alongside the three angles.
 */
enum { TURN_ACROSS_FIRST = 0x1 };

/**
 * A square the client hangs off a face of a model and keeps turned towards the eye, whatever way
 * round the model is. The client reads what one is out of the cache and hands over what it found,
 * so nothing here has to know where the kinds are kept.
 */
typedef struct {
    int face;
    int label;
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
    int angle;

    /** Whether the face it hangs off is left undrawn, so that only the square shows. */
    int insteadOfTheFace;
} Billboard;

/** Where in the group list a label's vertices sit. */
typedef struct {
    int start;
    int count;
} LabelGroup;

typedef struct {
    int vertexCount;

    /**
     * How many of the vertices have a direction worked out for them.
     *
     * The client counts the vertices its faces are built from separately from the vertices it
     * hands over, because the ones past this point belong to billboards and to particles and are
     * never shaded. The normals are only this long, so anything walking both arrays at once stops
     * here and finishes the vertices on its own.
     */
    int maxVertex;

    int faceCount;

    /**
     * Where every vertex is, four floats apart.
     *
     * The client hands them over as whole numbers and they are kept as floats, because everything
     * the client does to a model afterwards, moving it, resizing it, turning it, is done in floats
     * and leaves them somewhere between two whole numbers.
     */
    float *vertices;

    short *faceA;
    short *faceB;
    short *faceC;
    short *faceColour;
    short *faceTexture;

    /**
     * Where each corner of each face sits on the texture it wears, six floats to a face, worked
     * out once when the model is built and never again.
     */
    float *faceUV;

    /**
     * Which of the pieces the client built the model from each vertex came from, one bit per
     * piece. A player is one model built from a head, a torso and so on, and each piece is moved
     * into place on its own.
     */
    short *vertexPiece;
    signed char *faceAlpha;
    signed char *shadingType;

    /**
     * Which vertices move together, gathered into a list per label.
     *
     * An animation names a label and everything it does applies to the whole group at once. The
     * client hands over a label per vertex; this is that turned inside out, because an animation
     * asks the question the other way round and asks it several hundred times a frame.
     */
    LabelGroup *labelTable;
    int labelGroups;
    unsigned short *labelVertices;

    /**
     * The vertices the client hangs particles off: three for every emitter, then one for every
     * effector, in one flat run.
     */
    int *particleVertices;
    int emitters;
    int effectors;

    int minX;
    int maxX;
    int minY;
    int maxY;
    int minZ;
    int maxZ;
    int radiusCylinder;
    int radiusSphere;

    int ambient;
    int contrast;

    /**
     * What the client said it would do to the model, as the bits it passed when it built one.
     *
     * A model is built with room only for what this asks for, so anything else is refused. This is
     * not the same as the features the client asks for, which say how a model is drawn rather than
     * what may be done to it.
     */
    int functions;

    /**
     * What the client said the model would be drawn with, which is a different set of bits from
     * the functions and says how rather than what.
     */
    int features;

    /** Whether the box and the two radii still describe where the vertices are. */
    int measured;

    /** Whether any face is see-through, which the client asks so that it can draw in two passes. */
    int transparent;

    /** Whether any face wears a texture that moves of its own accord. */
    int movingTextures;

    /** Whether the animation now open has moved anything the light depends on. */
    int animated;

    /** Whether mirror (Java_sw3d_Model_mirror) has flipped faceB/faceC winding relative to faceUV corners 1 and 2. */
    int mirrored;

    /**
     * Where the animation now open is turning and stretching the model about.
     *
     * An animation sets this from the average of a group of vertices and then works relative to
     * it, so it is carried from one step of the animation to the next.
     */
    float pivot[3];

    Normal *normals;
    Normal *faceNormals;

    /**
     * The direction a vertex faces once a neighbouring model has had a say, or null while no
     * neighbour has.
     *
     * Two models built side by side meet along an edge, and a vertex on that edge is shaded by
     * the faces of both of them rather than only by its own. This is where the neighbour's
     * directions are gathered, and a vertex with anything here is shaded by this instead of by
     * the direction its own faces gave it.
     */
    Normal *sharedNormals;

    /**
     * The colour each corner of each face takes, or null when it has yet to be worked out.
     *
     * It is worked out the first time the model is drawn rather than when it is built, because
     * everything that moves a vertex moves the direction it faces with it and the client moves a
     * model about a great deal between building it and drawing it.
     */
    uint32_t *shade;

    /** The squares the client hangs off faces and keeps turned towards the eye. */
    int billboardCount;
    Billboard *billboards;

    /**
     * Which billboard hangs off each face, or nothing where none does. This is kept the other way
     * round from the run above because the face loop asks about a face rather than a billboard.
     */
    int *faceBillboard;
} Model;

static Model *modelOf(JNIEnv *env, jobject self) {
    return (Model *) (intptr_t) nativeIdOf(env, self);
}

/**
 * Reference-counted 16-byte-aligned buffer for sharing immutable/read-only model arrays across
 * Java_sw3d_Model_copy copies with copy-on-write safety in mutators.
 */
typedef struct {
    uint32_t refs;
    uint32_t bytes;
    uint64_t pad;
} SharedBuf;

static void *sbufAlloc(size_t count, size_t elemSize) {
    if (count == 0 || elemSize == 0) {
        return NULL;
    }
    if (count > ((size_t) 0x7fffffffu - sizeof(SharedBuf)) / elemSize) {
        return NULL;
    }
    size_t payload = count * elemSize;
    SharedBuf *hdr = (SharedBuf *) calloc(1, sizeof(SharedBuf) + payload);
    if (hdr == NULL) {
        return NULL;
    }
    hdr->refs = 1;
    hdr->bytes = (uint32_t) payload;
    return (void *) (hdr + 1);
}

static void *sbufRetain(void *ptr) {
    if (ptr == NULL) {
        return NULL;
    }
    SharedBuf *hdr = ((SharedBuf *) ptr) - 1;
    hdr->refs++;
    return ptr;
}

static void sbufRelease(void *ptr) {
    if (ptr == NULL) {
        return;
    }
    SharedBuf *hdr = ((SharedBuf *) ptr) - 1;
    if (hdr->refs <= 1) {
        free(hdr);
    } else {
        hdr->refs--;
    }
}

static void *sbufDuplicate(const void *ptr) {
    if (ptr == NULL) {
        return NULL;
    }
    const SharedBuf *src = ((const SharedBuf *) ptr) - 1;
    size_t payload = (size_t) src->bytes;
    SharedBuf *dst = (SharedBuf *) malloc(sizeof(SharedBuf) + payload);
    if (dst == NULL) {
        return NULL;
    }
    dst->refs = 1;
    dst->bytes = src->bytes;
    if (payload > 0) {
        memcpy(dst + 1, ptr, payload);
    }
    return (void *) (dst + 1);
}

static void *sbufEnsureUnique(void *ptr) {
    if (ptr == NULL) {
        return NULL;
    }
    SharedBuf *hdr = ((SharedBuf *) ptr) - 1;
    if (hdr->refs <= 1) {
        return ptr;
    }
    void *copy = sbufDuplicate(ptr);
    if (copy == NULL) {
        return NULL;
    }
    hdr->refs--;
    return copy;
}

static inline int safeDiv(int a, int b) {
    if (b == 0) {
        return 0;
    }
    if (a == INT32_MIN && b == -1) {
        return INT32_MIN;
    }
    return a / b;
}

/**
 * Takes the three arrays the client hands over and lays them out a vertex at a time, as floats.
 */
static float *sbufCopyVertices(JNIEnv *env, jintArray x, jintArray y, jintArray z, int count) {
    if (x == NULL || y == NULL || z == NULL || count <= 0) {
        return NULL;
    }

    int *held = calloc((size_t) count, sizeof(int));
    float *laid = sbufAlloc((size_t) count * VERTEX_STRIDE, sizeof(float));

    if (held == NULL || laid == NULL) {
        free(held);
        sbufRelease(laid);
        return NULL;
    }

    jintArray sources[3] = {x, y, z};
    for (int lane = 0; lane < 3; lane++) {
        (*env)->GetIntArrayRegion(env, sources[lane], 0, count, (jint *) held);
        for (int vertex = 0; vertex < count; vertex++) {
            laid[(size_t) vertex * VERTEX_STRIDE + lane] = (float) held[vertex];
        }
    }

    free(held);
    return laid;
}

/**
 * Whether the model was built to allow all of this, throwing back into the client when it was not.
 */
static int allowed(JNIEnv *env, const Model *model, int functions) {
    int req = functions & 0xfffff;
    if (((model->functions & 0xfffff) & req) == req) {
        return 1;
    }

    jclass complaint = (*env)->FindClass(env, "java/lang/IllegalStateException");
    if (complaint != NULL) {
        (*env)->ThrowNew(env, complaint, NULL);
    }
    return 0;
}

static float *vertexAt(Model *model, int vertex) {
    return model->vertices + (size_t) vertex * VERTEX_STRIDE;
}

/** How many the client put in an array, or none at all when it gave none. */
static int lengthOf(JNIEnv *env, jarray source) {
    return source == NULL ? 0 : (int) (*env)->GetArrayLength(env, source);
}

static int *copyInts(JNIEnv *env, jintArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    int *copy = calloc((size_t) count, sizeof(int));
    if (copy != NULL) {
        (*env)->GetIntArrayRegion(env, source, 0, count, (jint *) copy);
    }
    return copy;
}

static short *copyShorts(JNIEnv *env, jshortArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    short *copy = calloc((size_t) count, sizeof(short));
    if (copy != NULL) {
        (*env)->GetShortArrayRegion(env, source, 0, count, (jshort *) copy);
    }
    return copy;
}

static int *sbufCopyInts(JNIEnv *env, jintArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    int *copy = sbufAlloc((size_t) count, sizeof(int));
    if (copy != NULL) {
        (*env)->GetIntArrayRegion(env, source, 0, count, (jint *) copy);
    }
    return copy;
}

static short *sbufCopyShorts(JNIEnv *env, jshortArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    short *copy = sbufAlloc((size_t) count, sizeof(short));
    if (copy != NULL) {
        (*env)->GetShortArrayRegion(env, source, 0, count, (jshort *) copy);
    }
    return copy;
}

static signed char *sbufCopyBytes(JNIEnv *env, jbyteArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    signed char *copy = sbufAlloc((size_t) count, sizeof(signed char));
    if (copy != NULL) {
        (*env)->GetByteArrayRegion(env, source, 0, count, (jbyte *) copy);
    }
    return copy;
}

/**
 * Turns the label the client puts on each vertex into a list of vertices per label.
 *
 * A label of less than nothing means the vertex belongs to no group and is left out. The groups
 * run from nothing to the largest label that appeared, so a model that uses only high labels
 * carries empty groups below them.
 */
static void gatherLabels(JNIEnv *env, Model *model, jintArray vertexLabel) {
    if (vertexLabel == NULL || (*env)->GetArrayLength(env, vertexLabel) == 0) {
        return;
    }

    int given = (*env)->GetArrayLength(env, vertexLabel);
    int room = given > model->vertexCount ? given : model->vertexCount;
    int *labels = calloc((size_t) room, sizeof(int));
    if (labels == NULL) {
        return;
    }
    (*env)->GetIntArrayRegion(env, vertexLabel, 0, given, (jint *) labels);

    int groups = 1;
    int largest = 0;
    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        if (labels[vertex] > largest) {
            largest = labels[vertex];
        }
    }
    if (model->vertexCount > 0) {
        groups = largest + 1;
    }

    model->labelTable = sbufAlloc((size_t) groups, sizeof(LabelGroup));
    if (model->labelTable == NULL) {
        free(labels);
        return;
    }
    model->labelGroups = groups;

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        if (labels[vertex] >= 0 && labels[vertex] < groups) {
            model->labelTable[labels[vertex]].count++;
        }
    }

    int running = 0;
    for (int group = 0; group < groups; group++) {
        model->labelTable[group].start = running;
        running += model->labelTable[group].count;
    }

    model->labelVertices = sbufAlloc((size_t) (running == 0 ? 1 : running), sizeof(unsigned short));
    if (model->labelVertices == NULL) {
        sbufRelease(model->labelTable);
        model->labelTable = NULL;
        model->labelGroups = 0;
        free(labels);
        return;
    }

    int *placed = calloc((size_t) groups, sizeof(int));
    if (placed == NULL) {
        sbufRelease(model->labelTable);
        sbufRelease(model->labelVertices);
        model->labelTable = NULL;
        model->labelVertices = NULL;
        model->labelGroups = 0;
        free(labels);
        return;
    }

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        int label = labels[vertex];
        if (label >= 0 && label < groups) {
            model->labelVertices[model->labelTable[label].start + placed[label]] =
                (unsigned short) vertex;
            placed[label]++;
        }
    }

    free(placed);
    free(labels);
}

static signed char *copyBytes(JNIEnv *env, jbyteArray source, int count) {
    if (source == NULL || count <= 0) {
        return NULL;
    }

    signed char *copy = calloc((size_t) count, sizeof(signed char));
    if (copy != NULL) {
        (*env)->GetByteArrayRegion(env, source, 0, count, (jbyte *) copy);
    }
    return copy;
}

/**
 * The smallest box the model sits in, and the two radii the renderer uses to decide whether it is
 * worth looking at.
 *
 * The cylinder ignores height, because the client turns models about the upright axis and a radius
 * that ignores height does not change when it does.
 *
 * Only the vertices the faces are built from are measured. A model carries more than those: the
 * ones past that point hold billboards and particles, and a box drawn around those would not be
 * the box the faces fill.
 *
 * The box starts at the ends of what a short can hold rather than at nothing, so a model that sits
 * entirely to one side of the middle is measured where it is rather than being stretched back to
 * include the middle. Every one of these is kept as a short, and a model larger than a short can
 * hold comes back wrapped.
 */
static void measure(Model *model) {
    float leastX = 32767.0f;
    float mostX = -32768.0f;
    float leastY = 32767.0f;
    float mostY = -32768.0f;
    float leastZ = 32767.0f;
    float mostZ = -32768.0f;
    float widest = 0.0f;
    float furthest = 0.0f;

    for (int vertex = 0; vertex < model->maxVertex; vertex++) {
        const float *at = vertexAt(model, vertex);
        float x = at[0];
        float y = at[1];
        float z = at[2];

        leastX = fminf(x, leastX);
        mostX = fmaxf(x, mostX);
        leastY = fminf(y, leastY);
        mostY = fmaxf(y, mostY);
        leastZ = fminf(z, leastZ);
        mostZ = fmaxf(z, mostZ);

        float across = x * x + z * z;
        widest = fmaxf(across, widest);
        furthest = fmaxf(y * y + across, furthest);
    }

    model->minX = (short) (int) leastX;
    model->maxX = (short) (int) mostX;
    model->minY = (short) (int) leastY;
    model->maxY = (short) (int) mostY;
    model->minZ = (short) (int) leastZ;
    model->maxZ = (short) (int) mostZ;
    model->radiusCylinder = (short) (int) (sqrtf(widest) + ROUNDING);
    model->radiusSphere = (short) (int) (sqrtf(furthest) + ROUNDING);
    model->measured = 1;
}

/** Measures the model again if anything has moved since it last was. */
static void measureIfNeeded(Model *model) {
    if (!model->measured) {
        measure(model);
    }
}

/**
 * The direction each vertex faces, taken as the average of the unit normals of the faces meeting
 * there.
 *
 * A face may ask for its own direction instead, in which case it keeps one of its own and hands
 * nothing to its corners, and a face may ask for neither and is left without a direction at all.
 *
 * A face with no area contributes nothing but is still counted, which drags the average of every
 * corner it touches towards nothing. That is what the toolkit does and it is kept.
 */
static void calculateNormals(Model *model) {
    sbufRelease(model->normals);
    sbufRelease(model->faceNormals);
    model->normals = NULL;
    model->faceNormals = NULL;

    int shaded = model->maxVertex > model->vertexCount ? model->maxVertex : model->vertexCount;
    if (shaded <= 0 || model->faceCount <= 0 || model->vertices == NULL
        || model->faceA == NULL || model->faceB == NULL || model->faceC == NULL) {
        return;
    }
    model->normals = sbufAlloc((size_t) shaded, sizeof(Normal));
    model->faceNormals = sbufAlloc((size_t) model->faceCount, sizeof(Normal));
    if (model->normals == NULL || model->faceNormals == NULL) {
        sbufRelease(model->normals);
        sbufRelease(model->faceNormals);
        model->normals = NULL;
        model->faceNormals = NULL;
        return;
    }

    for (int face = 0; face < model->faceCount; face++) {
        int a = (unsigned short) model->faceA[face];
        int b = (unsigned short) model->faceB[face];
        int c = (unsigned short) model->faceC[face];
        if (a >= model->vertexCount || b >= model->vertexCount || c >= model->vertexCount) {
            continue;
        }

        const float *from = vertexAt(model, a);
        const float *toB = vertexAt(model, b);
        const float *toC = vertexAt(model, c);

        float abx = toB[0] - from[0];
        float aby = toB[1] - from[1];
        float abz = toB[2] - from[2];
        float acx = toC[0] - from[0];
        float acy = toC[1] - from[1];
        float acz = toC[2] - from[2];

        float nx = aby * acz - abz * acy;
        float ny = abz * acx - abx * acz;
        float nz = abx * acy - aby * acx;

        float length = sqrtf((nz * nz + ny * ny) + nx * nx);
        if (length != 0.0f) {
            float scale = 1.0f / length;
            nx *= scale;
            ny *= scale;
            nz *= scale;
        }

        int shading = model->shadingType == NULL ? 0 : model->shadingType[face];

        if (shading == 1) {
            Normal *normal = &model->faceNormals[face];
            normal->x = nx;
            normal->y = ny;
            normal->z = nz;
            normal->magnitude = 1.0f;
        } else if (shading == 0) {
            int corners[3] = {a, b, c};
            for (int corner = 0; corner < 3; corner++) {
                Normal *normal = &model->normals[corners[corner]];
                normal->x += nx;
                normal->y += ny;
                normal->z += nz;
                normal->magnitude += 1.0f;
            }
        }
    }

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        Normal *normal = &model->normals[vertex];
        if (normal->magnitude != 0.0f) {
            float scale = 1.0f / normal->magnitude;
            normal->x *= scale;
            normal->y *= scale;
            normal->z *= scale;
            normal->magnitude = 1.0f;
        }
    }
}

/**
 * The direction a vertex is shaded by, which is the one a neighbouring model gave it if any
 * neighbour has, and the one its own faces gave it otherwise.
 */
static const Normal *cornerNormal(const Model *model, int vertex) {
    if (model->sharedNormals != NULL && model->sharedNormals[vertex].magnitude != 0.0f) {
        return &model->sharedNormals[vertex];
    } else {
        return &model->normals[vertex];
    }
}

/**
 * The colour a face is lit from once the texture it wears has had its say.
 *
 * A face wearing no texture, or one the client has none to give, is lit from its own colour.
 */
static uint32_t throughTexture(const Model *model, int face, uint32_t unlit) {
    if (model->faceTexture == NULL || model->faceTexture[face] == -1) {
        return unlit;
    }

    const TextureMetrics *metrics =
        textureMetricsFor((unsigned short) model->faceTexture[face]);
    if (metrics == NULL) {
        return unlit;
    }

    return texturedUnlitColour(unlit, model->ambient, metrics->alpha, metrics->brightness);
}

/**
 * How strongly the sun's side of a face is lit, divided by the model's contrast.
 *
 * A face shaded by the directions of its corners and a face shaded by one direction of its own are
 * lit with different strengths, three quarters of a whole apart. That is how the toolkit does it.
 */
static const float SMOOTH_CONTRAST = 768.0f;
static const float FLAT_CONTRAST = 512.0f;

/**
 * Works out what colour each corner of each face takes, from where the vertices are now.
 *
 * A model that has no directions worked out for it gets them here, because everything that moves
 * a vertex throws them away and this is the first thing afterwards that needs them.
 */
static void lightModel(Model *model) {
    if (model->faceColour == NULL || model->faceCount <= 0
        || model->faceA == NULL || model->faceB == NULL || model->faceC == NULL) {
        return;
    }

    if (model->normals == NULL) {
        calculateNormals(model);
    }

    if (model->normals == NULL || model->faceNormals == NULL) {
        return;
    }

    sbufRelease(model->shade);
    model->shade = sbufAlloc((size_t) model->faceCount * 3, sizeof(uint32_t));
    if (model->shade == NULL) {
        return;
    }

    int shaded = model->maxVertex > model->vertexCount ? model->maxVertex : model->vertexCount;
    float strength = model->contrast == 0 ? 1.0f : SMOOTH_CONTRAST / (float) model->contrast;
    float flatStrength = model->contrast == 0 ? 1.0f : FLAT_CONTRAST / (float) model->contrast;

    for (int face = 0; face < model->faceCount; face++) {
        uint32_t unlit = unlitColour(model->faceColour[face] & 0xFFFF, model->ambient);
        unlit = throughTexture(model, face, unlit);
        const short *corners[3] = {model->faceA, model->faceB, model->faceC};

        int flat = model->shadingType != NULL && model->shadingType[face] != 0;

        for (int corner = 0; corner < 3; corner++) {
            int vIdx = (unsigned short) corners[corner][face];
            const Normal *normal = flat
                ? &model->faceNormals[face]
                : (vIdx < shaded ? cornerNormal(model, vIdx) : &model->faceNormals[face]);

            model->shade[face * 3 + corner] =
                sunlitColour(unlit, normal, flat ? flatStrength : strength);
        }
    }
}

/** Throws away the light the model is wearing, so that it is worked out again when it is drawn. */
static void unlight(Model *model) {
    sbufRelease(model->shade);
    model->shade = NULL;
}

/**
 * What every change to where a vertex sits ends in.
 *
 * The box the model sits in no longer describes it, and the direction each vertex faces has moved
 * with the vertex, so both are thrown away. The light is not: a model already wearing one keeps it
 * until something asks for it to be worked out again.
 *
 * A model the client said would be shaded has its directions worked out again straight away. Any
 * other model waits until the light is asked for, which is where they are worked out from.
 */
static void geometryChanged(Model *model) {
    model->measured = 0;

    sbufRelease(model->normals);
    sbufRelease(model->faceNormals);
    sbufRelease(model->sharedNormals);
    model->normals = NULL;
    model->faceNormals = NULL;
    model->sharedNormals = NULL;

    if ((model->features & NEEDS_NORMALS) != 0 && model->faceA != NULL
        && model->faceB != NULL && model->faceC != NULL) {
        calculateNormals(model);
    }
}

/**
 * Turns two of a place's three axes about the third.
 *
 * Which two, and which way round, is all that separates the three turns, so they share this.
 * `first` is the axis the sine is taken from and `second` the one it is taken off.
 */
static void turnPlace(float *place, int first, int second, float sine, float cosine) {
    float a = place[first];
    float b = place[second];

    place[second] = cosine * b - sine * a;
    place[first] = b * sine + a * cosine;
}

/**
 * The same turn for the three angles that are whole quarters of a circle, which are two places
 * swapped over and a sign rather than anything read from a table.
 */
static void quarterTurnPlace(float *place, int angle) {
    float across = place[ACROSS];
    float away = place[AWAY];

    if (angle == QUARTER) {
        place[ACROSS] = away;
        place[AWAY] = -across;
    } else if (angle == HALF) {
        place[ACROSS] = -across;
        place[AWAY] = -away;
    } else {
        place[ACROSS] = -away;
        place[AWAY] = across;
    }
}

/**
 * A direction is laid out as three floats and a fourth, the same as a vertex, so the turns read
 * one through the other.
 */
static float *normalPlace(Normal *normal) {
    return &normal->x;
}

static void turn(Model *model, int angle, int first, int second) {
    float sine = sineOf(angle);
    float cosine = cosineOf(angle);

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        turnPlace(vertexAt(model, vertex), first, second, sine, cosine);
    }
}

/**
 * Turns the model about the upright axis, carrying the direction every vertex and every face
 * looks in round with it rather than working them all out again.
 *
 * Only the vertices the faces are built from have a direction, so the rest are turned on their
 * own afterwards.
 */
static void turnWithNormals(Model *model, int angle) {
    model->vertices = sbufEnsureUnique(model->vertices);
    model->normals = sbufEnsureUnique(model->normals);
    if (model->faceNormals != NULL) {
        model->faceNormals = sbufEnsureUnique(model->faceNormals);
    }
    if (model->vertices == NULL || model->normals == NULL) {
        return;
    }

    int quarter = angle == QUARTER || angle == HALF || angle == THREE_QUARTERS;
    float sine = quarter ? 0.0f : sineOf(angle);
    float cosine = quarter ? 0.0f : cosineOf(angle);

    for (int vertex = 0; vertex < model->maxVertex; vertex++) {
        float *at = vertexAt(model, vertex);
        float *normal = normalPlace(&model->normals[vertex]);

        if (quarter) {
            quarterTurnPlace(at, angle);
            quarterTurnPlace(normal, angle);
        } else {
            turnPlace(at, ACROSS, AWAY, sine, cosine);
            turnPlace(normal, ACROSS, AWAY, sine, cosine);
        }
    }

    if (model->faceNormals != NULL) {
        for (int face = 0; face < model->faceCount; face++) {
            float *normal = normalPlace(&model->faceNormals[face]);
            if (quarter) {
                quarterTurnPlace(normal, angle);
            } else {
                turnPlace(normal, ACROSS, AWAY, sine, cosine);
            }
        }
    }

    for (int vertex = model->maxVertex; vertex < model->vertexCount; vertex++) {
        float *at = vertexAt(model, vertex);
        if (quarter) {
            quarterTurnPlace(at, angle);
        } else {
            turnPlace(at, ACROSS, AWAY, sine, cosine);
        }
    }

    model->measured = 0;
    unlight(model);
}

JNIEXPORT void JNICALL Java_sw3d_Model_create(JNIEnv *env, jobject self, jobject toolkit) {
    (void) toolkit;

    setNativeId(env, self, (jlong) (intptr_t) calloc(1, sizeof(Model)));
}

/**
 * Takes a copy of the mesh.
 *
 * The client is free to reuse every array it hands over the moment this returns, and it does, so
 * nothing here may be a view onto one of them.
 */
/** How many corners a face has, and how many numbers each of them sits on its texture by. */
enum { CORNERS = 3, UV = 2 };

/** The ways of placing a texture that are worked out here. */
enum { PLACED_BY_THREE_VERTICES = 0, PLACED_AROUND_AN_AXIS = 1, PLACED_BY_NEAREST_AXIS = 2,
       PLACED_ROUND_A_POINT = 3 };

/**
 * Where the corners of a face given the whole of its texture sit on it.
 *
 * A mesh that names no texture space at all reaches the far edge at a hundred and twenty seven,
 * one short of the width of a texture. A face inside a mesh that does name spaces, but belongs to
 * none of them, reaches a hundred and twenty eight. The two are not the same and both are kept.
 */
static const float WHOLE_TEXTURE[3][2] = {
    { 0.0f, 128.0f },
    { 128.0f, 128.0f },
    { 0.0f, 0.0f }
};

/** What the face's own direction is weighed against when the nearest axis is chosen. */
static const float AXIS_WHOLE = 64.0f;

/** What a direction a space names is held out of, and what one step of its turn is worth. */
static const float DIRECTION_WHOLE = 32767.0f;
enum { TURN_STEP = 64 };

/** What the numbers a space is shifted by are held out of. */
static const float SHIFT_WHOLE = 256.0f;

/** Where the middle of a texture falls, as a part of the whole of it. */
static const float TEXTURE_MIDDLE = 0.5f;

/** A whole turn in radians, which is what an angle round an axis is taken as a part of. */
static const float WHOLE_TURN = (float) (2.0 * M_PI);

/**
 * Half a turn in radians, which is what an angle away from the middle of a texture wrapped round
 * a point is taken as a part of. An angle away from the middle only ever reaches a quarter turn
 * either side, so half a turn is what carries it across the whole height of the texture.
 */
static const float HALF_TURN = (float) M_PI;

/**
 * How far a corner on the far side of the seam is carried to bring it back beside the others.
 *
 * A texture wrapped round a point comes back to itself once round, so a face that straddles the
 * place where it does has one corner a whole texture away from the other two. Carrying it back
 * lays the face across the seam rather than backwards across the whole texture.
 */
static const float WHOLE_WAY_ROUND = 1.0f;

/** What a space's three numbers are held out of when they scale a row of its turn. */
static const float SCALE_WHOLE = 1024.0f;

/**
 * How much of its turn each row of a space carries, which is not the same by way.
 *
 * A space laid along the nearest axis divides by its three numbers. One laid around an axis keeps
 * its first row whole and divides only the second, and reads its third number backwards when it is
 * given as a negative. Every other way multiplies.
 */
static void scalesOfSpace(int way, const int *named, float *into) {
    if (way == PLACED_BY_NEAREST_AXIS) {
        for (int row = 0; row < 3; row++) {
            into[row] = named[row] == 0 ? 0.0f : AXIS_WHOLE / (float) named[row];
        }
    } else if (way == PLACED_AROUND_AN_AXIS) {
        into[0] = 1.0f;
        into[2] = 1.0f;

        if (named[0] > 0) {
            into[2] = (float) named[0] / SCALE_WHOLE;
        } else if (named[0] < 0) {
            into[0] = (float) -named[0] / SCALE_WHOLE;
        }

        into[1] = named[1] == 0 ? 0.0f : AXIS_WHOLE / (float) named[1];
    } else {
        for (int row = 0; row < 3; row++) {
            into[row] = (float) named[row] / SCALE_WHOLE;
        }
    }
}

/**
 * The turn a space's texture is laid down through, as nine floats.
 *
 * A space names a direction and a turn about it, and the two together say which way round the
 * texture goes. The direction is held as whole numbers out of thirty two thousand seven hundred
 * and sixty seven, and the turn is counted in the same sixteen thousand three hundred and eighty
 * four steps of a circle as every other angle here.
 *
 * Each row is scaled by one of the three numbers the space carries, and a space of this way
 * divides by them rather than multiplying, so a larger number lays the texture across the model
 * more times rather than fewer.
 */
static void turnOfSpace(int directionAcross, int alongDirection, int directionAway, int turn,
                        const float *scale, float *into) {
    float t = (float) alongDirection * (1.0f / DIRECTION_WHOLE);
    float s = -0.0f - sqrtf(fmaxf(0.0f, 1.0f - t * t));
    float c = 1.0f - t;

    float reach = sqrtf((float) (directionAcross * directionAcross
        + directionAway * directionAway));
    float inv = reach == 0.0f ? 0.0f : 1.0f / reach;
    float x = reach == 0.0f ? 1.0f : (float) -directionAway * inv;
    float y = reach == 0.0f ? 0.0f : (float) directionAcross * inv;

    float angle = (float) ((turn & 0xFF) << 6) * ((float) (2.0 * M_PI) / 16384.0f);
    float turnCosine = cosf(angle);
    float turnSine = sinf(angle);

    float xx = (c * x) * x + t;
    float yy = (c * y) * y + t;
    float xy = (c * y) * x;
    float xs = s * x;
    float ys = s * y;

    into[0] = (xy * turnSine + xx * turnCosine) * scale[0];
    into[1] = (-xs * turnSine + ys * turnCosine) * scale[0];
    into[2] = (yy * turnSine + xy * turnCosine) * scale[0];
    into[3] = -ys * scale[1];
    into[4] = t * scale[1];
    into[5] = xs * scale[1];
    into[6] = (-turnSine * xx + xy * turnCosine) * scale[2];
    into[7] = (-turnSine * ys + -xs * turnCosine) * scale[2];
    into[8] = (-turnSine * xy + yy * turnCosine) * scale[2];
}

/** How many texels across a texture is, which is what a coordinate of one comes out as. */
static const float TEXTURE_ACROSS = 128.0f;

static void cross(const float *first, const float *second, float *into) {
    into[0] = first[1] * second[2] - first[2] * second[1];
    into[1] = first[2] * second[0] - first[0] * second[2];
    into[2] = first[0] * second[1] - first[1] * second[0];
}

static float dot(const float *first, const float *second) {
    return first[0] * second[0] + first[1] * second[1] + first[2] * second[2];
}

/**
 * One of the three vertices a texture space is built from, or none.
 *
 * A space that places its texture some other way leaves numbers here that are not vertices at all,
 * so what comes back is checked against the model rather than trusted.
 */
static int spaceVertex(const Model *model, const short *named, int space) {
    if (named == NULL) {
        return -1;
    }

    int vertex = named[space];
    return vertex >= 0 && vertex < model->vertexCount ? vertex : -1;
}

/**
 * Where a face's corners sit on the texture it wears.
 *
 * A texture space is three of the model's own vertices. The first is an origin and the other two
 * are the edges away from it, so a corner is placed by writing where it stands, relative to that
 * origin, in terms of those two edges. The two numbers that come out run from nothing at the
 * origin to one at the far end of an edge, and a texture is a hundred and twenty eight across.
 *
 * Neither edge need be square to the other, so neither is found by projecting straight onto it.
 * Each is found through the direction square to both the other edge and the face of them, which
 * is what leaves the two answers independent of one another.
 */
/**
 * One of the numbers every space carries, and how many spaces the mesh carries it for.
 *
 * A mesh only carries a number for as many spaces as needed it, and the ways differ in which
 * numbers they need, so the counts differ from one another and from how many spaces there are. A
 * space reaching past the end of one number is not thereby cut off from the others.
 */
typedef struct {
    const int *held;
    int along;
} SpaceNumber;

/** The same for a number a space carries in a single byte. */
typedef struct {
    const signed char *held;
    int along;
} SpaceByte;

/** Everything a space carries beyond the three numbers that name its direction. */
typedef struct {
    SpaceNumber scale[3];
    SpaceNumber shift[3];
    SpaceByte turn;
    SpaceByte facing;
} SpaceNumbers;

/** What a space that reaches past the end of a number is given instead, which is nothing. */
static int numberOf(const SpaceNumber *number, int space) {
    return number->held != NULL && space < number->along ? number->held[space] : 0;
}

static int byteOf(const SpaceByte *number, int space) {
    return number->held != NULL && space < number->along ? number->held[space] : 0;
}

/** The middle of the box every face of a space stands in, which is what it is measured from. */
typedef struct {
    float middle[3];
    int held;
} SpaceBox;

/**
 * How many texture spaces of one model are read. A model in the cache names far fewer than this,
 * and the working room a space needs is held on the stack, so the rest are left.
 */
enum { SPACE_LIMIT = 64 };

/** Further out than any place a model reaches, which a box is measured in from. */
static const float BEYOND_EVERY_PLACE = 2.0e9f;

/**
 * The box each space's faces stand in, so that a texture laid along an axis is measured from the
 * middle of what wears it rather than from where the model happens to sit in the world.
 */
static void boxesOfSpaces(const Model *model, const signed char *faceSpace, int spaces,
                          SpaceBox *boxes) {
    const short *corners[CORNERS] = {model->faceA, model->faceB, model->faceC};
    float least[SPACE_LIMIT][3];
    float most[SPACE_LIMIT][3];

    if (spaces > SPACE_LIMIT) {
        spaces = SPACE_LIMIT;
    }

    for (int space = 0; space < spaces; space++) {
        boxes[space].held = 0;
        for (int axis = 0; axis < 3; axis++) {
            least[space][axis] = BEYOND_EVERY_PLACE;
            most[space][axis] = -BEYOND_EVERY_PLACE;
        }
    }

    for (int face = 0; face < model->faceCount; face++) {
        if (model->faceTexture == NULL || model->faceTexture[face] == -1) {
            continue;
        }
        if (model->shadingType != NULL && model->shadingType[face] == HIDDEN_AT_A_JOIN) {
            continue;
        }
        int space = (unsigned char) faceSpace[face];
        if (space >= spaces) {
            continue;
        }

        boxes[space].held = 1;
        for (int corner = 0; corner < CORNERS; corner++) {
            int vIdx = (unsigned short) corners[corner][face];
            if (vIdx >= model->vertexCount) {
                continue;
            }
            const float *at = model->vertices
                + (size_t) vIdx * MODEL_VERTEX_STRIDE;

            for (int axis = 0; axis < 3; axis++) {
                if (least[space][axis] > at[axis]) {
                    least[space][axis] = at[axis];
                }
                if (at[axis] > most[space][axis]) {
                    most[space][axis] = at[axis];
                }
            }
        }
    }

    for (int space = 0; space < spaces; space++) {
        for (int axis = 0; axis < 3; axis++) {
            boxes[space].middle[axis] = (least[space][axis] + most[space][axis]) * 0.5f;
        }
    }
}

/**
 * Where a face's corners sit on a texture laid along whichever axis the face is most square to.
 *
 * The direction square to the face goes through the space's turn, and whichever of the three
 * answers is largest names the axis. The face is then laid on its texture by the other two, which
 * is what keeps a texture on a wall running up it and one on a floor running along it.
 *
 * Only the pairing this has a picture to be judged against is worked out. A face that names any
 * other is left alone and keeps the whole texture, as a space of a way that is not written does.
 */
static void placeByNearestAxis(Model *model, int face, int space, const float *turn,
                               const SpaceNumbers *numbers, const SpaceBox *box) {
    const short *corners[CORNERS] = {model->faceA, model->faceB, model->faceC};
    int v0 = (unsigned short) corners[0][face];
    int v1 = (unsigned short) corners[1][face];
    int v2 = (unsigned short) corners[2][face];
    if (v0 >= model->vertexCount || v1 >= model->vertexCount || v2 >= model->vertexCount) {
        return;
    }
    const float *first = model->vertices + (size_t) v0 * MODEL_VERTEX_STRIDE;
    const float *second = model->vertices + (size_t) v1 * MODEL_VERTEX_STRIDE;
    const float *third = model->vertices + (size_t) v2 * MODEL_VERTEX_STRIDE;

    int abX = (int) second[0] - (int) first[0];
    int abY = (int) second[1] - (int) first[1];
    int abZ = (int) second[2] - (int) first[2];
    int acX = (int) third[0] - (int) first[0];
    int acY = (int) third[1] - (int) first[1];
    int acZ = (int) third[2] - (int) first[2];

    float nx = (float) (abY * acZ - acY * abZ);
    float ny = (float) (abZ * acX - acZ * abX);
    float nz = (float) (abX * acY - acX * abY);

    float scaleX = AXIS_WHOLE / (float) numberOf(&numbers->scale[0], space);
    float scaleY = AXIS_WHOLE / (float) numberOf(&numbers->scale[1], space);
    float scaleZ = AXIS_WHOLE / (float) numberOf(&numbers->scale[2], space);

    float mappedX = ((nx * turn[0] + ny * turn[1]) + nz * turn[2]) / scaleX;
    float mappedY = ((nx * turn[3] + ny * turn[4]) + nz * turn[5]) / scaleY;
    float mappedZ = ((nx * turn[6] + ny * turn[7]) + nz * turn[8]) / scaleZ;

    float ax = mappedX < 0.0f ? -mappedX : mappedX;
    float ay = mappedY < 0.0f ? -mappedY : mappedY;
    float az = mappedZ < 0.0f ? -mappedZ : mappedZ;

    int axis;
    if (ax < ay && ay > az) {
        axis = mappedY > 0.0f ? 0 : 1;
    } else if (az > ax && az > ay) {
        axis = mappedZ <= 0.0f ? 3 : 2;
    } else if (mappedX > 0.0f) {
        axis = 4;
    } else {
        axis = 5;
    }

    int quarter = byteOf(&numbers->facing, space);
    float offsetU = (float) numberOf(&numbers->shift[0], space) / SHIFT_WHOLE;
    float offsetW = (float) numberOf(&numbers->shift[1], space) / SHIFT_WHOLE;
    float offsetV = (float) numberOf(&numbers->shift[2], space) / SHIFT_WHOLE;

    for (int corner = 0; corner < CORNERS; corner++) {
        const float *v = model->vertices + (size_t) ((unsigned short) corners[corner][face]) * MODEL_VERTEX_STRIDE;
        float x = v[0] - box->middle[0];
        float y = v[1] - box->middle[1];
        float z = v[2] - box->middle[2];

        float px = turn[0] * x + (turn[1] * y + turn[2] * z);
        float py = turn[5] * z + (turn[4] * y + turn[3] * x);
        float pz = z * turn[8] + (x * turn[6] + y * turn[7]);

        float across;
        float down;
        switch (axis) {
            case 0:
                across = TEXTURE_MIDDLE + (px + offsetU);
                down = TEXTURE_MIDDLE + (-pz + offsetV);
                break;
            case 1:
                across = (offsetU + px) + TEXTURE_MIDDLE;
                down = TEXTURE_MIDDLE + (pz + offsetV);
                break;
            case 2:
                across = TEXTURE_MIDDLE + (offsetU - px);
                down = TEXTURE_MIDDLE + (offsetW - py);
                break;
            case 3:
                across = TEXTURE_MIDDLE + (px + offsetU);
                down = (offsetW - py) + TEXTURE_MIDDLE;
                break;
            case 4:
                across = (offsetV + pz) + TEXTURE_MIDDLE;
                down = TEXTURE_MIDDLE + (-py + offsetW);
                break;
            default:
                across = TEXTURE_MIDDLE + (-pz + offsetV);
                down = (-py + offsetW) + TEXTURE_MIDDLE;
                break;
        }

        float turnedAcross = across;
        float turnedDown = down;

        if (quarter == 1) {
            turnedAcross = -down;
            turnedDown = across;
        } else if (quarter == 2) {
            turnedAcross = -across;
            turnedDown = -down;
        } else if (quarter == 3) {
            turnedAcross = down;
            turnedDown = -across;
        }

        float *into = model->faceUV + ((size_t) face * CORNERS + corner) * UV;
        into[0] = turnedAcross * TEXTURE_ACROSS;
        into[1] = turnedDown * TEXTURE_ACROSS;
    }
}

/**
 * Where a face's corners sit on a texture wrapped round an axis.
 *
 * How far round the axis the corner stands is the angle its place makes when the two rows square
 * to the axis are read as an across and an away, taken as a part of the whole turn. How far along
 * the axis it stands is the remaining row. That is what puts a texture round a barrel without a
 * seam anywhere but where the turn comes back to itself.
 */
static void placeAroundAxis(Model *model, int face, int space, const float *turn,
                            const SpaceNumbers *numbers, const SpaceBox *box) {
    const short *corners[CORNERS] = {model->faceA, model->faceB, model->faceC};
    float round = (float) numberOf(&numbers->scale[2], space) / SCALE_WHOLE;
    float shift = (float) numberOf(&numbers->shift[0], space) / SHIFT_WHOLE;
    int quarter = byteOf(&numbers->facing, space);
    float invTwoPi = 1.0f / WHOLE_TURN;
    float placed[CORNERS][UV];

    for (int corner = 0; corner < CORNERS; corner++) {
        int vIdx = (unsigned short) corners[corner][face];
        if (vIdx >= model->vertexCount) {
            return;
        }
        float x = model->vertices[(size_t) vIdx * MODEL_VERTEX_STRIDE + 0] - box->middle[0];
        float y = model->vertices[(size_t) vIdx * MODEL_VERTEX_STRIDE + 1] - box->middle[1];
        float z = model->vertices[(size_t) vIdx * MODEL_VERTEX_STRIDE + 2] - box->middle[2];

        float px = x * turn[0] + (y * turn[1] + z * turn[2]);
        float py = turn[5] * z + (turn[4] * y + turn[3] * x);
        float pz = z * turn[8] + (turn[7] * y + turn[6] * x);

        float across = atan2f(px, pz) * invTwoPi + TEXTURE_MIDDLE;
        float down = TEXTURE_MIDDLE + (py + shift);
        if (round != 1.0f) {
            across *= round;
        }

        if (quarter == 1) {
            placed[corner][0] = -down;
            placed[corner][1] = across;
        } else if (quarter == 2) {
            placed[corner][0] = -across;
            placed[corner][1] = -down;
        } else if (quarter == 3) {
            placed[corner][0] = down;
            placed[corner][1] = -across;
        } else {
            placed[corner][0] = across;
            placed[corner][1] = down;
        }
    }

    float halfPeriod = round / 2.0f;
    int wrapping = (quarter & 1) == 0 ? 0 : 1;
    for (int corner = 1; corner < CORNERS; corner++) {
        if (placed[corner][wrapping] - placed[0][wrapping] > halfPeriod) {
            placed[corner][wrapping] -= round;
        } else if (placed[0][wrapping] - placed[corner][wrapping] > halfPeriod) {
            placed[corner][wrapping] += round;
        }
    }

    for (int corner = 0; corner < CORNERS; corner++) {
        float *into = model->faceUV + ((size_t) face * CORNERS + corner) * UV;
        into[0] = placed[corner][0] * TEXTURE_ACROSS;
        into[1] = placed[corner][1] * TEXTURE_ACROSS;
    }
}

/**
 * Where a face's corners sit on a texture wrapped round a point.
 *
 * How far round the point the corner stands is the angle its place makes when the first and last
 * rows are read as an across and an away, and how far up or down it stands is the angle the
 * remaining row makes with the whole of its reach. That is what puts a texture on a ball.
 *
 * It has the same seam a texture round an axis has, where the way round comes back to itself, so
 * a face that straddles the seam has one corner a whole texture from the other two. Such a corner
 * is carried back, which lays the face across the seam rather than backwards across everything
 * between.
 */
static void placeRoundPoint(Model *model, int face, int space, const float *turn,
                            const SpaceNumbers *numbers, const SpaceBox *box) {
    const short *corners[CORNERS] = {model->faceA, model->faceB, model->faceC};
    float shift = (float) numberOf(&numbers->shift[0], space) / SHIFT_WHOLE;
    int quarter = byteOf(&numbers->facing, space);

    float placed[CORNERS][UV];

    for (int corner = 0; corner < CORNERS; corner++) {
        int vIdx = (unsigned short) corners[corner][face];
        if (vIdx >= model->vertexCount) {
            placed[corner][0] = TEXTURE_MIDDLE;
            placed[corner][1] = TEXTURE_MIDDLE;
            continue;
        }
        const float *v = model->vertices + (size_t) vIdx * MODEL_VERTEX_STRIDE;
        float x = v[0] - box->middle[0];
        float y = v[1] - box->middle[1];
        float z = v[2] - box->middle[2];

        float across = (turn[2] * z + x * turn[0]) + y * turn[1];
        float along = (z * turn[5] + x * turn[3]) + turn[4] * y;
        float away = (turn[7] * y + turn[6] * x) + turn[8] * z;
        float reach = sqrtf((away * away + along * along) + across * across);

        float round = atan2f(across, away) / WHOLE_TURN + TEXTURE_MIDDLE;
        float ratio = reach > 0.0f ? along / reach : 0.0f;
        if (ratio < -1.0f) {
            ratio = -1.0f;
        } else if (ratio > 1.0f) {
            ratio = 1.0f;
        }
        float up = (shift + asinf(ratio) / HALF_TURN) + TEXTURE_MIDDLE;

        if (quarter == 1) {
            placed[corner][0] = -up;
            placed[corner][1] = round;
        } else if (quarter == 2) {
            placed[corner][0] = -round;
            placed[corner][1] = -up;
        } else if (quarter == 3) {
            placed[corner][0] = up;
            placed[corner][1] = -round;
        } else {
            placed[corner][0] = round;
            placed[corner][1] = up;
        }
    }

    /* A quarter turn puts the way round the point in the other of the two, seam and all. */
    int wrapping = (quarter & 1) == 0 ? 0 : 1;
    for (int corner = 1; corner < CORNERS; corner++) {
        float first = placed[0][wrapping];
        float stood = placed[corner][wrapping];

        if (stood - first > TEXTURE_MIDDLE) {
            placed[corner][wrapping] = stood - WHOLE_WAY_ROUND;
        } else if (first - stood > TEXTURE_MIDDLE) {
            placed[corner][wrapping] = stood + WHOLE_WAY_ROUND;
        }
    }

    for (int corner = 0; corner < CORNERS; corner++) {
        float *into = model->faceUV + ((size_t) face * CORNERS + corner) * UV;
        into[0] = placed[corner][0] * TEXTURE_ACROSS;
        into[1] = placed[corner][1] * TEXTURE_ACROSS;
    }
}

/** One of the numbers every space carries, taken at the length the mesh handed it over at. */
static SpaceNumber spaceNumbers(JNIEnv *env, jintArray held) {
    SpaceNumber number;
    number.along = lengthOf(env, held);
    number.held = copyInts(env, held, number.along);
    return number;
}

static SpaceByte spaceBytes(JNIEnv *env, jbyteArray held) {
    SpaceByte number;
    number.along = lengthOf(env, held);
    number.held = (const signed char *) copyBytes(env, held, number.along);
    return number;
}

static void placeOnTexture(Model *model, const signed char *faceSpace, const signed char *wayOf,
                           int spaces, const short *originOf, const short *acrossOf,
                           const short *downOf, const SpaceNumbers *numbers) {
    if (model->faceUV == NULL || model->vertices == NULL) {
        return;
    }

    const short *corners[CORNERS] = {model->faceA, model->faceB, model->faceC};

    if (spaces > SPACE_LIMIT) {
        spaces = SPACE_LIMIT;
    }

    SpaceBox boxes[SPACE_LIMIT];
    float turns[SPACE_LIMIT * 9];
    boxesOfSpaces(model, faceSpace, spaces, boxes);

    /*
     * A face that belongs to no space, or to one placed a way that is not written, keeps the whole
     * of its texture, which is what a mesh naming no space at all gets.
     */
    for (int face = 0; face < model->faceCount; face++) {
        for (int corner = 0; corner < CORNERS; corner++) {
            float *into = model->faceUV + ((size_t) face * CORNERS + corner) * UV;
            into[0] = WHOLE_TEXTURE[corner][0];
            into[1] = WHOLE_TEXTURE[corner][1];
        }
    }

    for (int space = 0; space < spaces; space++) {
        if (wayOf == NULL || wayOf[space] == PLACED_BY_THREE_VERTICES) {
            continue;
        }

        int named[3] = {numberOf(&numbers->scale[0], space),
                        numberOf(&numbers->scale[1], space),
                        numberOf(&numbers->scale[2], space)};
        float scale[3];
        scalesOfSpace(wayOf[space], named, scale);

        turnOfSpace(originOf[space], acrossOf[space], downOf[space],
                    byteOf(&numbers->turn, space), scale, turns + space * 9);
    }

    for (int face = 0; face < model->faceCount; face++) {
        int space = faceSpace[face];
        if (space < 0 || space >= spaces) {
            continue;
        }

        /*
         * Only some of the several ways a texture may be placed are worked out here. A space that
         * asks for another of them is left alone, and its faces are given the whole texture.
         */
        int way = wayOf == NULL ? PLACED_BY_THREE_VERTICES : wayOf[space];

        if (way == PLACED_BY_NEAREST_AXIS || way == PLACED_AROUND_AN_AXIS
            || way == PLACED_ROUND_A_POINT) {
            if (boxes[space].held) {
                if (way == PLACED_BY_NEAREST_AXIS) {
                    placeByNearestAxis(model, face, space, turns + space * 9, numbers,
                                       &boxes[space]);
                } else if (way == PLACED_AROUND_AN_AXIS) {
                    placeAroundAxis(model, face, space, turns + space * 9, numbers,
                                    &boxes[space]);
                } else {
                    placeRoundPoint(model, face, space, turns + space * 9, numbers,
                                    &boxes[space]);
                }
            }
            continue;
        }

        if (way != PLACED_BY_THREE_VERTICES) {
            continue;
        }

        int origin = spaceVertex(model, originOf, space);
        int across = spaceVertex(model, acrossOf, space);
        int down = spaceVertex(model, downOf, space);

        if (origin == -1 || across == -1 || down == -1) {
            continue;
        }

        const float *at = model->vertices + (size_t) origin * MODEL_VERTEX_STRIDE;
        float edgeAcross[3];
        float edgeDown[3];

        for (int axis = 0; axis < 3; axis++) {
            edgeAcross[axis] =
                model->vertices[(size_t) across * MODEL_VERTEX_STRIDE + axis] - at[axis];
            edgeDown[axis] =
                model->vertices[(size_t) down * MODEL_VERTEX_STRIDE + axis] - at[axis];
        }

        float square[3];
        cross(edgeAcross, edgeDown, square);

        float alongAcross[3];
        float alongDown[3];
        cross(edgeDown, square, alongAcross);
        cross(edgeAcross, square, alongDown);

        float overAcross = 1.0f / ((alongAcross[2] * edgeAcross[2] + alongAcross[1] * edgeAcross[1]) + alongAcross[0] * edgeAcross[0]);
        float overDown = 1.0f / ((alongDown[2] * edgeDown[2] + alongDown[1] * edgeDown[1]) + alongDown[0] * edgeDown[0]);

        for (int corner = 0; corner < CORNERS; corner++) {
            int vIdx = (unsigned short) corners[corner][face];
            if (vIdx >= model->vertexCount) {
                continue;
            }
            float stands[3];
            for (int axis = 0; axis < 3; axis++) {
                stands[axis] =
                    model->vertices[(size_t) vIdx * MODEL_VERTEX_STRIDE + axis]
                    - at[axis];
            }

            float uVal = ((alongAcross[2] * stands[2] + alongAcross[1] * stands[1]) + alongAcross[0] * stands[0]) * overAcross;
            float vVal = ((alongDown[2] * stands[2] + alongDown[1] * stands[1]) + alongDown[0] * stands[0]) * overDown;
            float *into = model->faceUV + ((size_t) face * CORNERS + corner) * UV;
            into[0] = uVal * TEXTURE_ACROSS;
            into[1] = vVal * TEXTURE_ACROSS;
        }
    }
}

/**
 * Asks for every texture the model wears while it is being built, and keeps what the answers say
 * about the model as a whole.
 *
 * The asking is the point as much as the answers are. A texture the client has not handed over yet
 * is fetched here rather than in the middle of drawing, so the first frame a model appears in is
 * not the one that goes back to the client for its pixels.
 *
 * A face whose texture is blended keeps the whole model marked as see through, and a texture that
 * slides either way marks the model as wearing one. The two are answered separately, so one
 * texture may say both.
 */
static void takeTextures(Model *model) {
    if (model->faceTexture == NULL) {
        return;
    }

    short *uniqueTex = sbufEnsureUnique(model->faceTexture);
    if (uniqueTex == NULL) {
        return;
    }
    model->faceTexture = uniqueTex;

    for (int face = 0; face < model->faceCount; face++) {
        if (model->faceTexture[face] == -1) {
            continue;
        }

        const Texture *texture = textureFor((unsigned short) model->faceTexture[face]);
        if (texture == NULL) {
            continue;
        }

        const TextureMetrics *metrics = textureMetrics(texture);
        if (metrics->alphaBlendMode == 2) {
            model->transparent = 1;
        }

        if (metrics->speedU != 0 || metrics->speedV != 0) {
            model->movingTextures = 1;
        }

        /*
         * A player who has turned textures off keeps the ones the artwork says may not be turned
         * off. What the model says about its textures is settled first and from the real one, so
         * a model whose texture slides still says so; the face itself is then left bare, and is
         * lit and drawn as though it never carried one.
         */
        if ((model->features & TEXTURES_TURNED_OFF) != 0 && metrics->disableable) {
            model->faceTexture[face] = -1;
        } else if (metrics->skipFaces) {
            if (model->shadingType == NULL) {
                model->shadingType = sbufAlloc((size_t) model->faceCount, sizeof(signed char));
            }
            if (model->shadingType != NULL) {
                model->shadingType[face] = HIDDEN_AT_A_JOIN;
            }
            model->faceTexture[face] = -1;
        }
    }
}

/**
 * How many numbers the client sends for every billboard: seven describing it, and one more for
 * every billboard at the end of the run naming the group it belongs to.
 */
enum { BILLBOARD_NUMBERS = 8, BILLBOARD_DESCRIBED_BY = 7 };

/**
 * Takes the squares the client hangs off the faces of a model.
 *
 * The client reads what each one is out of the cache before it hands the model over, so what
 * arrives is what it found rather than which kind it was. Every billboard is described first and
 * the groups follow, and nothing here reads the groups: they say which billboards an animation
 * moves together, and no animation moves one yet.
 */
static void readBillboards(JNIEnv *env, Model *model, jintArray given) {
    if (given == NULL) {
        return;
    }

    int numbers = (int) (*env)->GetArrayLength(env, given);
    int count = numbers / BILLBOARD_NUMBERS;
    if (count <= 0 || model->faceCount <= 0) {
        return;
    }

    int *held = calloc((size_t) numbers, sizeof(int));
    if (held == NULL) {
        return;
    }

    (*env)->GetIntArrayRegion(env, given, 0, numbers, (jint *) held);

    model->billboards = sbufAlloc((size_t) count, sizeof(Billboard));
    model->faceBillboard = sbufAlloc((size_t) model->faceCount, sizeof(int));

    if (model->billboards == NULL || model->faceBillboard == NULL) {
        sbufRelease(model->billboards);
        sbufRelease(model->faceBillboard);
        model->billboards = NULL;
        model->faceBillboard = NULL;
        free(held);
        return;
    }

    for (int face = 0; face < model->faceCount; face++) {
        model->faceBillboard[face] = -1;
    }

    model->billboardCount = count;

    for (int at = 0; at < count; at++) {
        const int *said = &held[at * BILLBOARD_DESCRIBED_BY];
        Billboard *billboard = &model->billboards[at];

        billboard->face = said[0];
        billboard->label = held[count * BILLBOARD_DESCRIBED_BY + at];
        billboard->wide = said[1];
        billboard->high = said[2];
        billboard->texture = said[3];
        billboard->colourOp = said[4];
        billboard->blendMode = said[5];
        billboard->insteadOfTheFace = said[6] != 0;
        billboard->scaleX = 1.0f;
        billboard->scaleY = 1.0f;
        billboard->offsetX = 0.0f;
        billboard->offsetY = 0.0f;
        billboard->angle = 0;

        if (billboard->face >= 0 && billboard->face < model->faceCount) {
            int f = billboard->face;
            model->faceBillboard[f] = at;
            int alpha = model->faceAlpha == NULL ? 0 : ((unsigned char) model->faceAlpha[f]);
            int hsl = model->faceColour == NULL ? 0 : (model->faceColour[f] & 0xFFFF);
            billboard->colour = ((uint32_t) (255 - alpha) << 24) | (colourOf(hsl) & 0xFFFFFFu);

            if (model->vertices != NULL && model->faceA != NULL && model->faceB != NULL && model->faceC != NULL) {
                int a = (unsigned short) model->faceA[f];
                int b = (unsigned short) model->faceB[f];
                int c = (unsigned short) model->faceC[f];
                if (a < model->vertexCount && b < model->vertexCount && c < model->vertexCount) {
                    float *va = vertexAt(model, a);
                    float *vb = vertexAt(model, b);
                    float *vc = vertexAt(model, c);
                    for (int axis = 0; axis < 3; axis++) {
                        float mid = ((vb[axis] + vc[axis]) + va[axis]) * (1.0f / 3.0f);
                        va[axis] = vb[axis] = vc[axis] = mid;
                    }
                    model->faceA[f] = model->faceB[f] = (short) c;
                }
            }
        }
    }

    free(held);
}

JNIEXPORT void JNICALL Java_sw3d_Model_build(JNIEnv *env, jobject self, jobject toolkit, jobject pool,
                                 jint vertexCount, jint maxVertex,
                                 jintArray vertexX, jintArray vertexY, jintArray vertexZ,
                                 jintArray vertexLabel, jshortArray originModels,
                                 jint faceCount,
                                 jshortArray faceA, jshortArray faceB, jshortArray faceC,
                                 jbyteArray shadingType, jbyteArray facePriority,
                                 jbyteArray faceAlpha, jbyteArray faceTexSpace,
                                 jshortArray faceColour, jshortArray faceTexture,
                                 jintArray faceLabel, jbyte globalPriority,
                                 jshortArray unknown, jint texSpaceCount,
                                 jbyteArray texMappingType,
                                 jshortArray texSpaceDefA, jshortArray texSpaceDefB,
                                 jshortArray texSpaceDefC,
                                 jintArray texSpaceScaleX, jintArray texSpaceScaleY,
                                 jintArray texSpaceScaleZ,
                                 jbyteArray texRotation, jbyteArray texDirection,
                                 jintArray texOffsetX, jintArray texOffsetY, jintArray texOffsetZ,
                                 jintArray particles, jint emitterCount, jint effectorCount,
                                 jint functions, jint features, jint ambient, jint contrast,
                                 jintArray billboards) {
    (void) toolkit;
    (void) pool;

    (void) facePriority;
    (void) faceLabel;
    (void) globalPriority;
    (void) unknown;

    if (vertexCount < 0) vertexCount = 0;
    if (faceCount < 0) faceCount = 0;
    if (maxVertex < 0) maxVertex = 0;
    if (maxVertex > vertexCount) maxVertex = vertexCount;
    if (emitterCount < 0) emitterCount = 0;
    if (effectorCount < 0) effectorCount = 0;

    Model *model = calloc(1, sizeof(Model));
    if (model == NULL) {
        return;
    }

    model->vertexCount = vertexCount;
    model->maxVertex = maxVertex;
    model->faceCount = faceCount;
    model->ambient = ambient;
    model->contrast = contrast;
    model->functions = functions;
    model->features = features;

    model->vertices = sbufCopyVertices(env, vertexX, vertexY, vertexZ, vertexCount);

    model->faceA = sbufCopyShorts(env, faceA, faceCount);
    model->faceB = sbufCopyShorts(env, faceB, faceCount);
    model->faceC = sbufCopyShorts(env, faceC, faceCount);
    model->faceColour = sbufCopyShorts(env, faceColour, faceCount);
    model->faceTexture = sbufCopyShorts(env, faceTexture, faceCount);
    model->vertexPiece = sbufCopyShorts(env, originModels, vertexCount);
    model->emitters = emitterCount;
    model->effectors = effectorCount;
    model->particleVertices = sbufCopyInts(env, particles, emitterCount * 3 + effectorCount);
    model->faceAlpha = sbufCopyBytes(env, faceAlpha, faceCount);
    model->shadingType = sbufCopyBytes(env, shadingType, faceCount);
    gatherLabels(env, model, vertexLabel);

    takeTextures(model);
    readBillboards(env, model, billboards);

    signed char *faceSpace = (signed char *) copyBytes(env, faceTexSpace, faceCount);
    if (faceSpace != NULL && model->faceA != NULL && model->faceB != NULL
        && model->faceC != NULL) {
        model->faceUV = sbufAlloc((size_t) faceCount * CORNERS * UV, sizeof(float));

        /*
         * A mesh may say it has more spaces than it carries the numbers for, so the count is
         * brought down to what every space needs before any of it is read.
         */
        jarray everySpace[] = {texSpaceDefA, texSpaceDefB, texSpaceDefC, texMappingType};
        for (size_t which = 0; which < sizeof(everySpace) / sizeof(everySpace[0]); which++) {
            int held = lengthOf(env, everySpace[which]);
            if (held < texSpaceCount) {
                texSpaceCount = held;
            }
        }

        short *originOf = copyShorts(env, texSpaceDefA, texSpaceCount);
        short *acrossOf = copyShorts(env, texSpaceDefB, texSpaceCount);
        short *downOf = copyShorts(env, texSpaceDefC, texSpaceCount);
        signed char *wayOf = (signed char *) copyBytes(env, texMappingType, texSpaceCount);

        /*
         * A space placed by three vertices carries none of these, and a mesh only holds as many
         * of them as the spaces that needed them. Each is therefore taken at the length it
         * arrived with, and a space past the end of one is still placed by the others.
         */
        SpaceNumbers numbers;
        numbers.scale[0] = spaceNumbers(env, texSpaceScaleX);
        numbers.scale[1] = spaceNumbers(env, texSpaceScaleY);
        numbers.scale[2] = spaceNumbers(env, texSpaceScaleZ);
        numbers.shift[0] = spaceNumbers(env, texOffsetX);
        numbers.shift[1] = spaceNumbers(env, texOffsetY);
        numbers.shift[2] = spaceNumbers(env, texOffsetZ);
        numbers.turn = spaceBytes(env, texRotation);
        numbers.facing = spaceBytes(env, texDirection);

        placeOnTexture(model, faceSpace, wayOf, texSpaceCount, originOf, acrossOf, downOf,
                       &numbers);

        free((void *) numbers.scale[0].held);
        free((void *) numbers.scale[1].held);
        free((void *) numbers.scale[2].held);
        free((void *) numbers.shift[0].held);
        free((void *) numbers.shift[1].held);
        free((void *) numbers.shift[2].held);
        free((void *) numbers.turn.held);
        free((void *) numbers.facing.held);
        free(wayOf);
        free(originOf);
        free(acrossOf);
        free(downOf);
    }
    free(faceSpace);

    if (model->vertices != NULL) {
        measure(model);

        if (model->faceA != NULL && model->faceB != NULL && model->faceC != NULL) {
            calculateNormals(model);
        }
    }

    setNativeId(env, self, (jlong) (intptr_t) model);
}

/**
 * Lets go of everything the model holds, leaving it empty rather than freeing it.
 */
static void emptyModel(Model *model) {
    sbufRelease(model->vertices);
    sbufRelease(model->faceA);
    sbufRelease(model->faceB);
    sbufRelease(model->faceC);
    sbufRelease(model->faceColour);
    sbufRelease(model->faceTexture);
    sbufRelease(model->faceUV);
    sbufRelease(model->vertexPiece);
    sbufRelease(model->particleVertices);
    sbufRelease(model->faceAlpha);
    sbufRelease(model->shadingType);
    sbufRelease(model->labelTable);
    sbufRelease(model->labelVertices);
    sbufRelease(model->normals);
    sbufRelease(model->faceNormals);
    sbufRelease(model->sharedNormals);
    sbufRelease(model->shade);
    sbufRelease(model->billboards);
    sbufRelease(model->faceBillboard);

    memset(model, 0, sizeof *model);
}

JNIEXPORT void JNICALL Java_sw3d_Model_dispose(JNIEnv *env, jobject self, jboolean immediate) {
    (void) immediate;

    Model *model = modelOf(env, self);
    if (model == NULL) {
        return;
    }

    emptyModel(model);
    free(model);

    setNativeId(env, self, 0);
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMinX(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->minX;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMaxX(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->maxX;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMinY(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->minY;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMinZ(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->minZ;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMaxZ(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->maxZ;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getCylinderRadius(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->radiusCylinder;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getContrast(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    return model == NULL ? 0 : model->contrast;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getAmbient(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    return model == NULL ? 0 : model->ambient;
}

/** What the client said it would do to the model when it built one. */
JNIEXPORT jint JNICALL Java_sw3d_Model_getFunctions(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    return model == NULL ? 0 : model->functions;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getMaxY(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->maxY;
}

JNIEXPORT jint JNICALL Java_sw3d_Model_getSphereRadius(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return 0;
    }

    measureIfNeeded(model);
    return model->radiusSphere;
}

/**
 * How much light the model has before the sun reaches it. Changing it does not relight the model:
 * the client sets this before it builds one.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_setAmbient(JNIEnv *env, jobject self, jint ambient) {
    Model *model = modelOf(env, self);
    if (model != NULL) {
        model->ambient = ambient;
    }
}

JNIEXPORT void JNICALL Java_sw3d_Model_setContrast(JNIEnv *env, jobject self, jint contrast) {
    Model *model = modelOf(env, self);
    if (model != NULL) {
        model->contrast = contrast;
    }
}

/**
 * Moves every vertex.
 *
 * The box the model sits in is left alone, so a model that has been moved still answers where it
 * was before the move until something else makes it measure itself again. That is what the toolkit
 * does, and it is kept.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_translate(JNIEnv *env, jobject self, jint x, jint y, jint z) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if ((x != 0 && !allowed(env, model, MAY_CHANGE_X))
        || (y != 0 && !allowed(env, model, MAY_CHANGE_Y))
        || (z != 0 && !allowed(env, model, MAY_CHANGE_Z))) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        float *at = vertexAt(model, vertex);
        at[0] += (float) x;
        at[1] += (float) y;
        at[2] += (float) z;
    }
}

/**
 * Stretches every vertex, where a hundred and twenty eight leaves an axis as it is.
 *
 * Each axis is taken down to the whole number below, so a model stretched and then stretched back
 * does not come out where it started.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_scale(JNIEnv *env, jobject self, jint x, jint y, jint z) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if ((x != FULL && !allowed(env, model, MAY_CHANGE_X))
        || (y != FULL && !allowed(env, model, MAY_CHANGE_Y))
        || (z != FULL && !allowed(env, model, MAY_CHANGE_Z))) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    float scale[3] = {
        (float) x * OVER_FULL,
        (float) y * OVER_FULL,
        (float) z * OVER_FULL
    };
    int wanted[3] = {x, y, z};

    for (int lane = 0; lane < 3; lane++) {
        if (wanted[lane] == FULL) {
            continue;
        }

        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            float *at = vertexAt(model, vertex);
            at[lane] = floorf(at[lane] * scale[lane]);
        }
    }

    geometryChanged(model);
}

/**
 * Gives every face wearing one colour another one, and forgets the light that was worked out for
 * the model so that it is worked out again with the new colours.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_recolour(JNIEnv *env, jobject self, jshort from, jshort to) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->faceColour == NULL || !allowed(env, model, MAY_RECOLOUR)) {
        return;
    }

    short *uniqueColour = sbufEnsureUnique(model->faceColour);
    if (uniqueColour == NULL) {
        return;
    }
    model->faceColour = uniqueColour;

    for (int face = 0; face < model->faceCount; face++) {
        if (model->faceColour[face] == from) {
            model->faceColour[face] = to;
        }
    }

    unlight(model);
}

/** 742 model::tint interpolates each specified component of the packed HSL towards its target. */
JNIEXPORT void JNICALL Java_sw3d_Model_tint(JNIEnv *env, jobject self, jint hue, jint saturation,
        jint lightness, jint weight) {
    Model *model = modelOf(env, self);
    if (model == NULL || !allowed(env, model, MAY_TINT) || model->faceColour == NULL) return;
    short *colours = sbufEnsureUnique(model->faceColour);
    if (colours == NULL) return;
    model->faceColour = colours;
    for (int i = 0; i < model->faceCount; i++) {
        unsigned int packed = (unsigned short) colours[i];
        int h = packed >> 10, s = (packed >> 7) & 7, l = packed & 127;
        if (hue != -1) h += ((hue - h) * weight) >> 7;
        if (saturation != -1) s += ((saturation - s) * weight) >> 7;
        if (lightness != -1) l += ((lightness - l) * weight) >> 7;
        colours[i] = (short) ((h << 10) | (s << 7) | l);
    }
    unlight(model);
}

/**
 * Turns the model about the upright axis.
 *
 * A quarter, a half and three quarters of a circle are done by swapping two places over, because
 * a sine read from the table is not exactly one and a model turned four times through the table
 * does not come back where it started.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_rotateY(JNIEnv *env, jobject self, jint angle) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if (!allowed(env, model, MAY_CHANGE_X | MAY_CHANGE_Z)) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    if (angle == QUARTER || angle == HALF || angle == THREE_QUARTERS) {
        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            quarterTurnPlace(vertexAt(model, vertex), angle);
        }
    } else {
        turn(model, angle, ACROSS, AWAY);
    }

    geometryChanged(model);
}

/**
 * Turns the model about the upright axis, carrying the directions round with it.
 *
 * A model with no directions worked out for it is turned the ordinary way, which works them out
 * again from where the vertices ended up.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_rotateYWithNormals(JNIEnv *env, jobject self, jint angle) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if (!allowed(env, model, MAY_CHANGE_X | MAY_TURN_NORMALS | MAY_CHANGE_Z)) {
        return;
    }

    if (model->normals == NULL) {
        Java_sw3d_Model_rotateY(env, self, angle);
    } else {
        turnWithNormals(model, angle);
    }
}

/** Turns the model about the axis that runs across the picture. */
JNIEXPORT void JNICALL Java_sw3d_Model_rotateX(JNIEnv *env, jobject self, jint angle) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if (!allowed(env, model, MAY_CHANGE_Y | MAY_CHANGE_Z)) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    turn(model, angle, AWAY, UPRIGHT);
    geometryChanged(model);
}

/** Turns the model about the axis that runs into the picture. */
JNIEXPORT void JNICALL Java_sw3d_Model_rotateZ(JNIEnv *env, jobject self, jint angle) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if (!allowed(env, model, MAY_CHANGE_X | MAY_CHANGE_Y)) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    turn(model, angle, ACROSS, UPRIGHT);
    geometryChanged(model);
}

/**
 * Turns the model back to front.
 *
 * Every face is wound the other way round once its vertices have moved, so the two corners that
 * are not the first are swapped over. The directions are turned rather than worked out again,
 * and the light is thrown away because the corners a face is lit at have changed places.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_mirror(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL || !allowed(env, model, MAY_MIRROR)) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    if (model->normals != NULL) {
        Normal *uniqueNormals = sbufEnsureUnique(model->normals);
        if (uniqueNormals == NULL) {
            return;
        }
        model->normals = uniqueNormals;
    }

    if (model->faceNormals != NULL) {
        Normal *uniqueFaceNormals = sbufEnsureUnique(model->faceNormals);
        if (uniqueFaceNormals == NULL) {
            return;
        }
        model->faceNormals = uniqueFaceNormals;
    }

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        vertexAt(model, vertex)[AWAY] = -vertexAt(model, vertex)[AWAY];
    }

    if (model->normals != NULL) {
        for (int vertex = 0; vertex < model->maxVertex; vertex++) {
            model->normals[vertex].z = -model->normals[vertex].z;
        }
    }

    if (model->faceNormals != NULL) {
        for (int face = 0; face < model->faceCount; face++) {
            model->faceNormals[face].z = -model->faceNormals[face].z;
        }
    }

    short *wasB = model->faceB;
    model->faceB = model->faceC;
    model->faceC = wasB;
    model->mirrored = !model->mirrored;

    model->measured = 0;
    unlight(model);
}

/**
 * Narrows what the client may do to the model from here on.
 *
 * Only narrowing is allowed: a mask asking for anything the model was not already built for is a
 * mistake in the client. A model that gives up sharing its light is lit again. A face hidden at a
 * join stays hidden.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_narrowFunctions(JNIEnv *env, jobject self, jint functions) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return;
    }

    int req = functions & 0xfffff;
    int cur = model->functions & 0xfffff;
    if ((req & cur) != req) {
        jclass complaint = (*env)->FindClass(env, "java/lang/IllegalArgumentException");
        if (complaint != NULL) {
            (*env)->ThrowNew(env, complaint,
                "Can't re-enable previously disabled functions");
        }
        return;
    }

    if ((cur & MAY_SHARE_LIGHT) != 0 && (req & MAY_SHARE_LIGHT) == 0) {
        unlight(model);
    }

    model->functions = functions;
}

/**
 * Whether anything about the model can be seen through.
 */
JNIEXPORT jboolean JNICALL Java_sw3d_Model_isTranslucent(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return JNI_FALSE;
    }

    return model->transparent || model->faceAlpha != NULL ? JNI_TRUE : JNI_FALSE;
}

/** Whether any face wears a texture that moves of its own accord. */
JNIEXPORT jboolean JNICALL Java_sw3d_Model_hasMovingTextures(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    return model != NULL && model->movingTextures ? JNI_TRUE : JNI_FALSE;
}

/** 669..679: returns a copy of the per-face transparency array (or null when opaque). */
JNIEXPORT jbyteArray JNICALL Java_sw3d_Model_getFaceAlphas(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->faceAlpha == NULL) {
        return NULL;
    }
    jbyteArray out = (*env)->NewByteArray(env, model->faceCount);
    if (out != NULL && model->faceCount > 0) {
        (*env)->SetByteArrayRegion(env, out, 0, model->faceCount, (const jbyte *) model->faceAlpha);
    }
    return out;
}

/** 669..679: overwrites or composes per-face transparency with `alpha` over optional `base`. */
JNIEXPORT void JNICALL Java_sw3d_Model_setFaceAlphas(JNIEnv *env, jobject self, jbyte alpha, jbyteArray base) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->faceCount <= 0) {
        return;
    }
    if (model->faceAlpha == NULL) {
        model->faceAlpha = sbufAlloc((size_t) model->faceCount, sizeof(signed char));
        if (model->faceAlpha == NULL) {
            return;
        }
    } else {
        signed char *uniqueAlpha = sbufEnsureUnique(model->faceAlpha);
        if (uniqueAlpha == NULL) {
            return;
        }
        model->faceAlpha = uniqueAlpha;
    }
    int n = model->faceCount;
    if (base == NULL) {
        memset(model->faceAlpha, (unsigned char) alpha, (size_t) n);
    } else {
        jsize baseLen = (*env)->GetArrayLength(env, base);
        if (baseLen < n) {
            n = (int) baseLen;
        }
        (*env)->GetByteArrayRegion(env, base, 0, n, (jbyte *) model->faceAlpha);
        int invAlpha = 255 - ((unsigned char) alpha);
        for (int i = 0; i < n; i++) {
            int invBase = 255 - ((unsigned char) model->faceAlpha[i]);
            model->faceAlpha[i] = (signed char) (255 - (invBase * invAlpha) / 255);
        }
    }
    unlight(model);
}

/**
 * Gives every face wearing one texture another one.
 *
 * The light a model has already been given is kept unless the two textures are shaded through
 * differently, because working a model's light out again is far dearer than comparing two numbers
 * and most swaps are between textures that agree on both. A model swapped onto a texture that
 * slides either way is marked as wearing one.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_retexture(JNIEnv *env, jobject self, jshort from, jshort to) {
    Model *model = modelOf(env, self);
    if (model == NULL || !allowed(env, model, MAY_RETEXTURE)) {
        return;
    }

    if (model->faceTexture == NULL) {
        return;
    }

    short *uniqueTex = sbufEnsureUnique(model->faceTexture);
    if (uniqueTex == NULL) {
        return;
    }
    model->faceTexture = uniqueTex;

    /*
     * A player who has turned textures off is swapped onto a bare face rather than onto a texture
     * they asked not to see. What the model then says about sliding is settled from what it is
     * actually wearing, which is nothing, so it says it wears none.
     */
    const TextureMetrics *wanted = to == -1
        ? NULL
        : textureMetricsFor((unsigned short) to);
    short worn = wanted != NULL && (model->features & TEXTURES_TURNED_OFF) != 0
        && wanted->disableable ? (short) -1 : to;

    int swapped = 0;
    for (int face = 0; face < model->faceCount; face++) {
        if (model->faceTexture[face] == from) {
            model->faceTexture[face] = worn;
            swapped++;
        }
    }

    unsigned char fromAlpha = 0;
    unsigned char fromBrightness = 0;
    if (from != -1) {
        const TextureMetrics *metrics = textureMetricsFor((unsigned short) from);
        if (metrics != NULL) {
            fromAlpha = metrics->alpha;
            fromBrightness = metrics->brightness;
        }
    }

    unsigned char toAlpha = 0;
    unsigned char toBrightness = 0;
    if (worn != -1 && swapped > 0) {
        const TextureMetrics *metrics = textureMetricsFor((unsigned short) worn);
        if (metrics != NULL) {
            toAlpha = metrics->alpha;
            toBrightness = metrics->brightness;

            if (metrics->speedU != 0 || metrics->speedV != 0) {
                model->movingTextures = 1;
            }
        }
    }

    if (toAlpha != fromAlpha || fromBrightness != toBrightness) {
        unlight(model);
    }
}

/**
 * Which vertices a step of an animation moves.
 *
 * The labels name groups. A step may also be told to move only the pieces of the model named by
 * a mask, which is how a player's arms animate while the rest of it stands still, and a vertex is
 * then moved only if the piece it came from is one of them. A model built from a single piece
 * carries no piece to name, and is moved whatever the mask says.
 */
typedef struct {
    const int *labels;
    int count;
    int pieces;
    int byPiece;
} Chosen;

/**
 * The vertices a label names, or nothing when the label names no group.
 */
static const LabelGroup *groupOf(const Model *model, int label) {
    if (model->labelTable == NULL || label < 0 || label >= model->labelGroups) {
        return NULL;
    }

    const LabelGroup *group = &model->labelTable[label];
    return group->count <= 0 ? NULL : group;
}

static int groupVertex(const Model *model, const LabelGroup *group, int within) {
    return model->labelVertices[group->start + within];
}

/**
 * Sets the point the rest of the animation turns and stretches about.
 *
 * It is the average of where the named groups are, moved by the amount given. A step naming no
 * group at all, or naming only groups with nothing in them, puts it at the amount given on its
 * own.
 */
static int moves(const Model *model, const Chosen *chosen, int vertex) {
    return !chosen->byPiece || model->vertexPiece == NULL
        || (model->vertexPiece[vertex] & chosen->pieces) != 0;
}

static void pivotAt(Model *model, const Chosen *chosen, int x, int y, int z) {
    model->pivot[0] = 0.0f;
    model->pivot[1] = 0.0f;
    model->pivot[2] = 0.0f;

    int gathered = 0;

    for (int named = 0; named < chosen->count; named++) {
        const LabelGroup *group = groupOf(model, chosen->labels[named]);
        if (group == NULL) {
            continue;
        }

        for (int within = 0; within < group->count; within++) {
            int vertex = groupVertex(model, group, within);
            if (vertex < 0 || vertex >= model->vertexCount || !moves(model, chosen, vertex)) {
                continue;
            }

            const float *at = vertexAt(model, vertex);
            model->pivot[0] += at[0];
            model->pivot[1] += at[1];
            model->pivot[2] += at[2];
            gathered++;
        }
    }

    if (gathered == 0) {
        model->pivot[0] = (float) x;
        model->pivot[1] = (float) y;
        model->pivot[2] = (float) z;
    } else {
        model->pivot[0] = model->pivot[0] / (float) gathered + (float) x;
        model->pivot[1] = model->pivot[1] / (float) gathered + (float) y;
        model->pivot[2] = model->pivot[2] / (float) gathered + (float) z;
    }
}

static void moveBy(Model *model, const Chosen *chosen, int x, int y, int z) {
    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    for (int named = 0; named < chosen->count; named++) {
        const LabelGroup *group = groupOf(model, chosen->labels[named]);
        if (group == NULL) {
            continue;
        }

        for (int within = 0; within < group->count; within++) {
            int vertex = groupVertex(model, group, within);
            if (vertex < 0 || vertex >= model->vertexCount || !moves(model, chosen, vertex)) {
                continue;
            }

            float *at = vertexAt(model, vertex);
            at[0] += (float) x;
            at[1] += (float) y;
            at[2] += (float) z;
        }
    }
}

/**
 * Turns a place about the pivot by three angles in turn.
 *
 * Which of the three goes first is the caller's, because the client asks for the across axis
 * first for some steps and the into-the-picture one first for others, and the two orders do not
 * give the same answer. An angle of nothing is skipped rather than turned through, which matters
 * because the table's sine of nothing is exact and its cosine of nothing is one.
 */
static void turnAboutPivot(float *place, int across, int upright, int away, int acrossFirst) {
    int order[3] = {away, across, upright};
    int axes[3][2] = {{ACROSS, UPRIGHT}, {AWAY, UPRIGHT}, {ACROSS, AWAY}};

    if (acrossFirst) {
        order[0] = across;
        order[1] = away;
        axes[0][0] = AWAY;
        axes[0][1] = UPRIGHT;
        axes[1][0] = ACROSS;
        axes[1][1] = UPRIGHT;
    }

    for (int step = 0; step < 3; step++) {
        if (order[step] != 0) {
            turnPlace(place, axes[step][0], axes[step][1],
                sineOf(order[step]), cosineOf(order[step]));
        }
    }
}

/**
 * Turns the named groups about the pivot, and their directions with them when the model was
 * built to allow it and the caller asked.
 */
static void turnBy(Model *model, const Chosen *chosen, int across, int upright, int away,
                   int order, int alsoNormals) {
    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    int acrossFirst = (order & TURN_ACROSS_FIRST) != 0;

    for (int named = 0; named < chosen->count; named++) {
        const LabelGroup *group = groupOf(model, chosen->labels[named]);
        if (group == NULL) {
            continue;
        }

        for (int within = 0; within < group->count; within++) {
            int vertex = groupVertex(model, group, within);
            if (vertex < 0 || vertex >= model->vertexCount || !moves(model, chosen, vertex)) {
                continue;
            }

            float *at = vertexAt(model, vertex);

            at[0] -= model->pivot[0];
            at[1] -= model->pivot[1];
            at[2] -= model->pivot[2];

            turnAboutPivot(at, across, upright, away, acrossFirst);

            at[0] += model->pivot[0];
            at[1] += model->pivot[1];
            at[2] += model->pivot[2];
        }
    }

    if (!alsoNormals || model->normals == NULL
        || (model->functions & MAY_TURN_NORMALS_WHILE_ANIMATING) == 0) {
        return;
    }

    Normal *uniqueNormals = sbufEnsureUnique(model->normals);
    if (uniqueNormals == NULL) {
        return;
    }
    model->normals = uniqueNormals;

    for (int named = 0; named < chosen->count; named++) {
        const LabelGroup *group = groupOf(model, chosen->labels[named]);
        if (group == NULL) {
            continue;
        }

        for (int within = 0; within < group->count; within++) {
            int vertex = groupVertex(model, group, within);
            if (vertex < 0 || vertex >= model->maxVertex || !moves(model, chosen, vertex)) {
                continue;
            }

            turnAboutPivot(normalPlace(&model->normals[vertex]),
                across, upright, away, acrossFirst);
        }
    }
}

/**
 * Stretches the named groups away from the pivot, where a hundred and twenty eight leaves an
 * axis the length it already is.
 */
static void stretchBy(Model *model, const Chosen *chosen, int x, int y, int z) {
    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    float scale[3] = {(float) x, (float) y, (float) z};

    for (int named = 0; named < chosen->count; named++) {
        const LabelGroup *group = groupOf(model, chosen->labels[named]);
        if (group == NULL) {
            continue;
        }

        for (int within = 0; within < group->count; within++) {
            int vertex = groupVertex(model, group, within);
            if (vertex < 0 || vertex >= model->vertexCount || !moves(model, chosen, vertex)) {
                continue;
            }

            float *at = vertexAt(model, vertex);

            for (int lane = 0; lane < 3; lane++) {
                at[lane] -= model->pivot[lane];
            }
            for (int lane = 0; lane < 3; lane++) {
                at[lane] = scale[lane] * at[lane] * OVER_STRETCH;
            }
            for (int lane = 0; lane < 3; lane++) {
                at[lane] += model->pivot[lane];
            }
        }
    }
}

/**
 * One step of an animation, applied to every vertex carrying one of the labels named.
 *
 * The model is named by the handle rather than by the object, because the client has it to hand
 * and calls this several hundred times a frame.
 *
 * The steps that move a particle, fade a face or turn a billboard are not here. Particles are not
 * built yet, and fading needs the faces gathered by label, which the toolkit works out while it
 * works out where a texture sits.
 */
/**
 * One step of an animation, applied to whichever vertices the step names.
 */
static void animationStep(Model *model, const Chosen *chosen, int step,
                          int x, int y, int z, int order, int alsoNormals) {
    if (step == PIVOT_AT) {
        pivotAt(model, chosen, x, y, z);
    } else if (step == MOVE_BY) {
        moveBy(model, chosen, x, y, z);
    } else if (step == TURN_BY) {
        turnBy(model, chosen, x, y, z, order, alsoNormals);
    } else if (step == STRETCH_BY) {
        stretchBy(model, chosen, x, y, z);
    }
}

/**
 * Reads the labels a step names out of the array the client handed over.
 */
static int *labelsOf(JNIEnv *env, jintArray named, int *count) {
    *count = named == NULL ? 0 : (*env)->GetArrayLength(env, named);
    if (*count <= 0) {
        return NULL;
    }

    int *labels = calloc((size_t) *count, sizeof(int));
    if (labels == NULL) {
        *count = 0;
        return NULL;
    }

    (*env)->GetIntArrayRegion(env, named, 0, *count, (jint *) labels);
    return labels;
}

JNIEXPORT void JNICALL Java_sw3d_Model_animate(JNIEnv *env, jobject self, jlong handle, jint step,
                                 jintArray named, jint x, jint y, jint z, jint order,
                                 jboolean alsoNormals) {
    (void) self;

    Model *model = (Model *) (intptr_t) handle;
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    Chosen chosen;
    chosen.labels = labelsOf(env, named, &chosen.count);
    chosen.pieces = 0;
    chosen.byPiece = 0;

    animationStep(model, &chosen, step, x, y, z, order, alsoNormals == JNI_TRUE);

    free((void *) chosen.labels);
}

/**
 * One step of an animation, applied only to the pieces of the model the mask names.
 *
 * This is how a player waves an arm while the rest of it stands still: the client animates the
 * same model several times over, naming a different set of the pieces it was built from each
 * time.
 *
 * The client also has room to weigh each step by a matrix handed over alongside, and never uses
 * it: every call site passes nothing. The toolkit this replaces has a second copy of every step
 * for that case, and none of it is written here.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_animatePieces(JNIEnv *env, jobject self, jint step, jintArray named,
                                 jint x, jint y, jint z, jboolean alsoNormals,
                                 jint pieces, jintArray weights) {
    (void) weights;

    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    Chosen chosen;
    chosen.labels = labelsOf(env, named, &chosen.count);
    chosen.pieces = pieces;
    chosen.byPiece = 1;

    animationStep(model, &chosen, step, x, y, z, 0, alsoNormals == JNI_TRUE);

    free((void *) chosen.labels);
}

/**
 * Makes one model into a copy of another, keeping only the right to do what the mask allows.
 *
 * Immutable and read-only arrays are shared via reference-counted SharedBuf headers, and only
 * arrays the requested function mask may mutate are eagerly duplicated (with copy-on-write safety
 * in every mutator). Building into a local struct guarantees atomic self-copy (source == copy)
 * and clean rollback with an IllegalStateException on allocation failure.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_copy(JNIEnv *env, jobject self, jobject into, jobject scratch,
                                  jint functions, jboolean reused, jboolean deep) {
    (void) scratch;
    (void) reused;

    Model *source = modelOf(env, self);
    Model *copy = modelOf(env, into);
    if (source == NULL || copy == NULL) {
        jclass complaint = (*env)->FindClass(env, "java/lang/IllegalStateException");
        if (complaint != NULL) {
            (*env)->ThrowNew(env, complaint, "Cannot copy null or disposed model");
        }
        return;
    }

    int reqFunctions = functions & 0xfffff;
    int srcFunctions = source->functions & 0xfffff;
    if ((reqFunctions & srcFunctions) != reqFunctions) {
        jclass complaint = (*env)->FindClass(env, "java/lang/IllegalArgumentException");
        if (complaint != NULL) {
            (*env)->ThrowNew(env, complaint,
                "Can't re-enable previously disabled functions");
        }
        return;
    }

    /*
     * A copy that will keep the light works the model it came from out first, and wears the
     * answer. That matters because the client turns such a copy immediately afterwards, and a
     * turn does not throw the light away: the copy is meant to be lit as the model it came from
     * stood, not as it ends up.
     */
    if (deep == JNI_TRUE && (reqFunctions & MAY_CHANGE_THE_LIGHT) == 0 && source->shade == NULL) {
        lightModel(source);
    }

    if (deep == JNI_TRUE && (reqFunctions & MAY_CHANGE_THE_DIRECTIONS) == 0
        && source->normals == NULL) {
        calculateNormals(source);
    }

    Model built;
    memset(&built, 0, sizeof built);

    size_t faces = (size_t) source->faceCount;

    built.vertexCount = source->vertexCount;
    built.maxVertex = source->maxVertex;
    built.faceCount = source->faceCount;
    built.ambient = source->ambient;
    built.contrast = source->contrast;
    built.features = source->features;
    built.functions = functions;
    built.transparent = source->transparent;
    built.movingTextures = source->movingTextures;
    built.mirrored = source->mirrored;

    built.measured = source->measured;
    if (source->measured) {
        built.minX = source->minX;
        built.maxX = source->maxX;
        built.minY = source->minY;
        built.maxY = source->maxY;
        built.minZ = source->minZ;
        built.maxZ = source->maxZ;
        built.radiusCylinder = source->radiusCylinder;
        built.radiusSphere = source->radiusSphere;
    }

    built.vertices = (reqFunctions & 0x37) == 0
        ? sbufRetain(source->vertices)
        : sbufDuplicate(source->vertices);
    built.faceA = sbufRetain(source->faceA);
    built.faceB = sbufRetain(source->faceB);
    built.faceC = sbufRetain(source->faceC);
    built.faceColour = (reqFunctions & 0x4080) == 0
        ? sbufRetain(source->faceColour)
        : sbufDuplicate(source->faceColour);
    built.faceTexture = (reqFunctions & 0x8000) == 0
        ? sbufRetain(source->faceTexture)
        : sbufDuplicate(source->faceTexture);
    built.faceUV = sbufRetain(source->faceUV);
    built.vertexPiece = sbufRetain(source->vertexPiece);
    built.shadingType = (reqFunctions & 0x10000) == 0
        ? sbufRetain(source->shadingType)
        : sbufDuplicate(source->shadingType);
    built.normals = (reqFunctions & (MAY_CHANGE_THE_DIRECTIONS | 0x37)) == 0
        ? sbufRetain(source->normals)
        : sbufDuplicate(source->normals);
    built.faceNormals = (reqFunctions & (MAY_CHANGE_THE_DIRECTIONS | 0x37)) == 0
        ? sbufRetain(source->faceNormals)
        : sbufDuplicate(source->faceNormals);

    if ((reqFunctions & MAY_CHANGE_THE_LIGHT) == 0) {
        built.shade = (reqFunctions & 0x80) == 0
            ? sbufRetain(source->shade)
            : sbufDuplicate(source->shade);
    }

    /*
     * A copy allowed to change how see-through a face is gets somewhere to keep that, whether or
     * not the model it came from had one. That is why such a copy answers that it can be seen
     * through when the original says it cannot.
     */
    if ((reqFunctions & MAY_CHANGE_ALPHA) == 0) {
        built.faceAlpha = sbufRetain(source->faceAlpha);
    } else if (source->faceAlpha != NULL) {
        built.faceAlpha = sbufDuplicate(source->faceAlpha);
    } else if (faces > 0) {
        built.faceAlpha = sbufAlloc(faces, sizeof(signed char));
    }

    if (source->billboardCount > 0 && source->billboards != NULL) {
        built.billboardCount = source->billboardCount;
        built.billboards = (reqFunctions & 0x20) == 0
            ? sbufRetain(source->billboards)
            : sbufDuplicate(source->billboards);
        built.faceBillboard = sbufRetain(source->faceBillboard);
    }
    if (source->particleVertices != NULL) {
        built.emitters = source->emitters;
        built.effectors = source->effectors;
        built.particleVertices = sbufRetain(source->particleVertices);
    }

    if (source->labelTable != NULL) {
        built.labelGroups = source->labelGroups;
        built.labelTable = sbufRetain(source->labelTable);
        built.labelVertices = sbufRetain(source->labelVertices);
    }

    int failed = 0;
    if (source->vertices != NULL && built.vertices == NULL) failed = 1;
    if (source->faceColour != NULL && built.faceColour == NULL) failed = 1;
    if (source->faceTexture != NULL && built.faceTexture == NULL) failed = 1;
    if (source->faceAlpha != NULL && built.faceAlpha == NULL) failed = 1;
    if ((reqFunctions & MAY_CHANGE_ALPHA) != 0 && faces > 0 && built.faceAlpha == NULL) failed = 1;
    if (source->shadingType != NULL && built.shadingType == NULL) failed = 1;
    if (source->normals != NULL && built.normals == NULL) failed = 1;
    if (source->faceNormals != NULL && built.faceNormals == NULL) failed = 1;
    if ((reqFunctions & MAY_CHANGE_THE_LIGHT) == 0 && source->shade != NULL && built.shade == NULL) failed = 1;
    if (source->billboardCount > 0 && source->billboards != NULL && built.billboards == NULL) failed = 1;

    if (failed) {
        emptyModel(&built);
        jclass complaint = (*env)->FindClass(env, "java/lang/IllegalStateException");
        if (complaint != NULL) {
            (*env)->ThrowNew(env, complaint, "Out of memory copying model");
        }
        return;
    }

    emptyModel(copy);
    *copy = built;
}

/**
 * Puts the vertices of some of the pieces the model was built from through a matrix.
 *
 * The pieces are named by a bit each, and a vertex belongs to the pieces its own word names. A
 * player is one model built from a head, a torso, a pair of legs and so on, and each of them is
 * carried to where its bone is on its own.
 *
 * Undoing a matrix takes the translation off first and then puts the point through the matrix the
 * other way round, which is its inverse as long as the rest of it only turns. Applying one is the
 * ordinary way round.
 *
 * Nothing here says the model has moved. The client puts a piece into place and takes it out
 * again either side of an animation, and measuring it in between would measure it where no frame
 * ever sees it.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_transformPieces(JNIEnv *env, jobject self, jlong matrix, jint pieces,
                                 jboolean undo) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL || model->vertexPiece == NULL) {
        return;
    }

    const float *rows = matrixRows((const void *) (intptr_t) matrix);
    if (rows == NULL) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    int limit = model->maxVertex < model->vertexCount ? model->maxVertex : model->vertexCount;
    for (int vertex = 0; vertex < limit; vertex++) {
        if ((model->vertexPiece[vertex] & pieces) == 0) {
            continue;
        }

        float *at = vertexAt(model, vertex);
        float was[VERTEX_STRIDE];
        memcpy(was, at, sizeof was);

        if (undo == JNI_TRUE) {
            for (int lane = 0; lane < VERTEX_STRIDE; lane++) {
                was[lane] -= rows[12 + lane];
            }

            for (int lane = 0; lane < VERTEX_STRIDE; lane++) {
                at[lane] = was[0] * rows[lane * 4]
                    + was[1] * rows[lane * 4 + 1]
                    + was[2] * rows[lane * 4 + 2];
            }
        } else {
            for (int lane = 0; lane < VERTEX_STRIDE; lane++) {
                at[lane] = was[0] * rows[lane]
                    + was[1] * rows[4 + lane]
                    + was[2] * rows[8 + lane]
                    + rows[12 + lane];
            }
        }
    }
}

/** 742 Java_h_aa passes a float array to model::matrix_partialtransform. */
JNIEXPORT void JNICALL Java_sw3d_Model_transformPiecesMatrix(JNIEnv *env, jobject self, jfloatArray matrix,
        jint pieces, jboolean undo) {
    Sw3dMatrix transform;
    readSw3dMatrix(env, matrix, &transform);
    Java_sw3d_Model_transformPieces(env, self, (jlong) (intptr_t) &transform, pieces, undo);
}

/**
 * Opens an animation, answering whether the model can be animated at all.
 *
 * A model with no labels on its vertices has nothing for an animation to move, so the client is
 * told to leave it alone. The distance the animation has carried the model so far starts at
 * nothing.
 */
JNIEXPORT jboolean JNICALL Java_sw3d_Model_beginAnimate(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->labelTable == NULL) {
        return JNI_FALSE;
    }

    model->pivot[0] = 0.0f;
    model->pivot[1] = 0.0f;
    model->pivot[2] = 0.0f;
    return JNI_TRUE;
}

/**
 * Closes an animation. The vertices have moved, so the box the model sits in no longer describes
 * it, and the light is thrown away only if the animation moved anything.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_endAnimate(JNIEnv *env, jobject self) {
    Model *model = modelOf(env, self);
    if (model == NULL) {
        return;
    }

    if (model->animated) {
        unlight(model);
        model->animated = 0;
    }

    model->measured = 0;
}

/**
 * How far apart two vertices may be and still count as the same place.
 *
 * The client hands the two models over in whole numbers, but a model that has been resized or
 * turned keeps its vertices between whole numbers, so the meeting is looked for by nearness
 * rather than by equality.
 */
static const float SAME_PLACE = 0.01f;

/** Somewhere for a neighbour's directions to be gathered, made the first time one is offered. */
static Normal *sharedNormalsOf(Model *model) {
    if (model->sharedNormals == NULL && model->maxVertex > 0) {
        model->sharedNormals = sbufAlloc((size_t) model->maxVertex, sizeof(Normal));
    }
    return model->sharedNormals;
}

/**
 * Lets two models that meet shade the edge they meet along as one surface.
 *
 * The client builds a wall as several models and stands them next to one another, and a corner
 * between two of them would otherwise show as a hard line, because each vertex of the join is
 * shaded only by the faces of the model it belongs to. Every vertex of one model that sits where
 * a vertex of the other does hands its direction over and takes the other's, and both are shaded
 * as though the two models were one.
 *
 * The second model is given where it stands relative to the first, because the two are built
 * about their own middles and only the client knows how far apart they are put.
 *
 * Both models have to have been built saying their light may still change, or neither has a light
 * left to change by the time this is asked for.
 *
 * The last thing the client passes asks for the faces of the join to be marked as shaded while
 * animating. The toolkit has never read it.
 */
JNIEXPORT void JNICALL Java_sw3d_Worker_mergeNormals(JNIEnv *env, jobject self, jlong worker, jlong first,
                                 jlong second, jint x, jint y, jint z, jboolean marked) {
    (void) self;
    (void) worker;
    (void) marked;

    Model *model = (Model *) (intptr_t) first;
    Model *neighbour = (Model *) (intptr_t) second;
    if (model == NULL || neighbour == NULL) {
        return;
    }

    if (!allowed(env, model, MAY_SHARE_LIGHT) || !allowed(env, neighbour, MAY_SHARE_LIGHT)) {
        return;
    }

    measureIfNeeded(model);
    if (model->normals == NULL) {
        calculateNormals(model);
    }
    measureIfNeeded(neighbour);
    if (neighbour->normals == NULL) {
        calculateNormals(neighbour);
    }

    if (model->normals == NULL || neighbour->normals == NULL) {
        return;
    }

    float awayX = (float) x;
    float awayY = (float) y;
    float awayZ = (float) z;

    for (int vertex = 0; vertex < model->maxVertex; vertex++) {
        Normal here = model->normals[vertex];
        if (here.magnitude == 0.0f) {
            continue;
        }

        const float *at = vertexAt(model, vertex);
        float upright = at[1] - awayY;
        if ((float) neighbour->minY > upright || upright > (float) neighbour->maxY) {
            continue;
        }

        float across = at[0] - awayX;
        if ((float) neighbour->minX > across || across > (float) neighbour->maxX) {
            continue;
        }

        float depth = at[2] - awayZ;
        if ((float) neighbour->minZ > depth || depth > (float) neighbour->maxZ) {
            continue;
        }

        for (int other = 0; other < neighbour->maxVertex; other++) {
            Normal there = neighbour->normals[other];
            const float *meets = vertexAt(neighbour, other);

            if (fabsf(across - meets[0]) >= SAME_PLACE
                || fabsf(depth - meets[2]) >= SAME_PLACE
                || fabsf(upright - meets[1]) >= SAME_PLACE
                || there.magnitude == 0.0f) {
                continue;
            }

            Normal *mine = sharedNormalsOf(model);
            Normal *theirs = sharedNormalsOf(neighbour);
            if (mine == NULL || theirs == NULL) {
                return;
            }

            if (mine[vertex].magnitude == 0.0f) {
                mine[vertex] = here;
            }
            if (theirs[other].magnitude == 0.0f) {
                theirs[other] = there;
            }

            mine[vertex].x += there.x;
            mine[vertex].y += there.y;
            mine[vertex].z += there.z;
            mine[vertex].magnitude += there.magnitude;

            theirs[other].x += here.x;
            theirs[other].y += here.y;
            theirs[other].z += here.z;
            theirs[other].magnitude += here.magnitude;
        }
    }
}

/**
 * The box the model sits in, measuring it again first when something has moved.
 *
 * The six are the least and most of each axis in turn, which is the order a caller wanting the
 * eight corners of the box wants them in.
 */
void modelBounds(void *handle, int *into) {
    Model *model = handle;

    measureIfNeeded(model);

    into[0] = model->minX;
    into[1] = model->maxX;
    into[2] = model->minY;
    into[3] = model->maxY;
    into[4] = model->minZ;
    into[5] = model->maxZ;
}

/** How wide the model is about its upright axis, measuring it again first if anything has moved. */
int modelRadius(void *handle) {
    Model *model = handle;

    measureIfNeeded(model);
    return model->radiusCylinder;
}

int modelVertexCount(const void *handle) {
    const Model *model = handle;
    return model == NULL ? 0 : model->vertexCount;
}

int modelFaceCount(const void *handle) {
    const Model *model = handle;
    return model == NULL ? 0 : model->faceCount;
}

const float *modelVertices(const void *handle) {
    return ((const Model *) handle)->vertices;
}

const short *modelFaceA(const void *handle) {
    return ((const Model *) handle)->faceA;
}

const short *modelFaceB(const void *handle) {
    return ((const Model *) handle)->faceB;
}

const short *modelFaceC(const void *handle) {
    return ((const Model *) handle)->faceC;
}

const float *modelFaceUV(const void *handle) {
    const Model *model = handle;
    return model->faceUV;
}

const short *modelFaceTexture(const void *handle) {
    const Model *model = handle;
    return model->faceTexture;
}

const short *modelFaceColour(const void *handle) {
    return ((const Model *) handle)->faceColour;
}

const Normal *modelNormals(const void *handle) {
    return ((const Model *) handle)->normals;
}

const Normal *modelFaceNormals(const void *handle) {
    return ((const Model *) handle)->faceNormals;
}

const uint32_t *modelShade(void *handle) {
    Model *model = handle;
    if (model->shade == NULL) {
        lightModel(model);
    }
    return model->shade;
}

/**
 * Whether this face wanted its own direction rather than the averaged one at its corners.
 */
/**
 * Which billboard hangs off a face, or nothing where none does.
 */
int modelFaceBillboard(const void *handle, int face) {
    const Model *model = handle;
    if (model->faceBillboard == NULL || face < 0 || face >= model->faceCount) {
        return -1;
    }

    return model->faceBillboard[face];
}

int modelBillboardCount(const void *handle) {
    const Model *model = handle;
    return model == NULL ? 0 : model->billboardCount;
}

void modelBillboard(const void *handle, int which, int *face, int *wide, int *high,
                    int *texture, int *colourOp, int *blendMode, int *insteadOfTheFace) {
    const Model *model = handle;
    const Billboard *billboard = &model->billboards[which];

    *face = billboard->face;
    *wide = billboard->wide;
    *high = billboard->high;
    *texture = billboard->texture;
    *colourOp = billboard->colourOp;
    *blendMode = billboard->blendMode;
    *insteadOfTheFace = billboard->insteadOfTheFace;
}

void modelBillboardFull(const void *handle, int which, int *face, int *wide, int *high,
                        int *texture, int *colourOp, int *blendMode, uint32_t *colour,
                        float *scaleX, float *scaleY, float *offsetX, float *offsetY) {
    const Model *model = handle;
    const Billboard *billboard = &model->billboards[which];

    *face = billboard->face;
    *wide = billboard->wide;
    *high = billboard->high;
    *texture = billboard->texture;
    *colourOp = billboard->colourOp;
    *blendMode = billboard->blendMode;
    *colour = billboard->colour;
    *scaleX = billboard->scaleX;
    *scaleY = billboard->scaleY;
    *offsetX = billboard->offsetX;
    *offsetY = billboard->offsetY;
}

int modelFaceShading(const void *handle, int face) {
    const Model *model = handle;
    return model->shadingType == NULL ? SHADED_SMOOTH : model->shadingType[face];
}

int modelFaceIsFlat(const void *handle, int face) {
    const Model *model = handle;
    return model->shadingType != NULL && model->shadingType[face] != 0;
}

/**
 * How many vertices the client has hung particles off: three for every emitter and one for every
 * effector.
 */
int modelParticleCount(const void *handle) {
    const Model *model = handle;
    return model->emitters * 3 + model->effectors;
}

const int *modelParticleVertices(const void *handle) {
    return ((const Model *) handle)->particleVertices;
}

int modelNeedsNormals(const void *handle) {
    return (((const Model *) handle)->features & NEEDS_NORMALS) != 0;
}

int modelAmbient(const void *handle) {
    return ((const Model *) handle)->ambient;
}

int modelContrast(const void *handle) {
    return ((const Model *) handle)->contrast;
}

/**
 * The right to be asked for a shadow, which a model is only built with when the client says it
 * stands somewhere a shadow will be wanted.
 */
enum { MAY_CAST_A_SHADOW = 0x40000 };

/**
 * How far the shadow of the model reaches, in shadow places.
 *
 * A shadow is the model dropped straight down and slid by however far the sun leans over the
 * height it is dropped through. Which end of the model's height slides furthest depends on which
 * way the sun leans, and the pair chosen here is the one that opens the shadow out rather than
 * closing it, so that every face of the model lands inside.
 */
static int shadowEdge(int edge, int height, int lean, int shift) {
    return (edge - ((height * lean) >> SUN_LEAN_SHIFT)) >> shift;
}

/**
 * Marks every place the model stands over, which is its shadow.
 *
 * A face that is fully clear, or that the client marked as one that lets light through, casts no
 * shadow. A face turned away from the ground casts none either, which is what the signed area of
 * the flattened face says.
 */
static void castShadow(Model *model, Shadow *shadow) {
    if (model->vertexCount <= 0 || model->faceCount <= 0) {
        return;
    }

    short *across = calloc((size_t) model->vertexCount, sizeof(short));
    short *down = calloc((size_t) model->vertexCount, sizeof(short));
    if (across == NULL || down == NULL) {
        free(across);
        free(down);
        return;
    }

    int leanAcross = sunLeanAcross();
    int leanAlong = sunLeanAlong();
    int shift = shadowShift();
    int left = shadowLeft(shadow);
    int top = shadowTop(shadow);

    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        const float *at = vertexAt(model, vertex);
        int height = (int) at[UPRIGHT];

        across[vertex] = (short) (shadowEdge((int) at[ACROSS], height, leanAcross, shift) - left);
        down[vertex] = (short) (shadowEdge((int) at[AWAY], height, leanAlong, shift) - top);
    }

    for (int face = 0; face < model->faceCount; face++) {
        if (model->faceAlpha != NULL && (unsigned char) model->faceAlpha[face] == 0xff) {
            continue;
        }

        if (model->shadingType != NULL && model->shadingType[face] == HIDDEN_AT_A_JOIN) {
            continue;
        }

        int a = (unsigned short) model->faceA[face];
        int b = (unsigned short) model->faceB[face];
        int c = (unsigned short) model->faceC[face];
        if (a >= model->vertexCount || b >= model->vertexCount || c >= model->vertexCount) {
            continue;
        }

        int turned = (down[b] - down[c]) * (across[a] - across[b])
            - (across[c] - across[b]) * (down[b] - down[a]);

        if (turned > 0) {
            shadowMarkTriangle(shadow, down[a], down[b], down[c],
                across[a], across[b], across[c]);
        }
    }

    free(across);
    free(down);
}

Shadow *shadowOfModel(void *handle, Shadow *reuse) {
    Model *model = handle;
    if (model->faceCount == 0) {
        return NULL;
    }

    measureIfNeeded(model);

    int leanAcross = sunLeanAcross();
    int leanAlong = sunLeanAlong();
    int shift = shadowShift();

    int nearHeight = leanAcross > 0 ? model->maxY : model->minY;
    int farHeight = leanAcross > 0 ? model->minY : model->maxY;
    int left = shadowEdge(model->minX, nearHeight, leanAcross, shift);
    int right = shadowEdge(model->maxX, farHeight, leanAcross, shift);

    nearHeight = leanAlong > 0 ? model->maxY : model->minY;
    farHeight = leanAlong > 0 ? model->minY : model->maxY;
    int top = shadowEdge(model->minZ, nearHeight, leanAlong, shift);
    int bottom = shadowEdge(model->maxZ, farHeight, leanAlong, shift);

    int width = right - left + 1;
    int height = bottom - top + 1;

    Shadow *shadow;
    if (shadowCanHold(reuse, width, height)) {
        shadowClear(reuse);
        shadow = reuse;
    } else {
        shadow = shadowNew(width, height);
        if (shadow == NULL) {
            return NULL;
        }
    }

    shadowSetBounds(shadow, left, top, right, bottom);
    castShadow(model, shadow);
    return shadow;
}

/**
 * The shadow the model casts, using the one the client offers where it is large enough.
 *
 * The client keeps hold of the shadow it was given last time so that the same run of places is
 * used again rather than being taken and given back every frame. When that one cannot be reused
 * a new one goes back in its place.
 */
JNIEXPORT jobject JNICALL Java_sw3d_Model_getShadow(JNIEnv *env, jobject self, jobject held) {
    Model *model = modelOf(env, self);
    if (model == NULL || !allowed(env, model, MAY_CAST_A_SHADOW)) {
        return NULL;
    }

    Shadow *reuse = held == NULL ? NULL : (Shadow *) (intptr_t) nativeIdOf(env, held);
    Shadow *shadow = shadowOfModel(model, reuse);

    if (shadow == NULL) {
        return NULL;
    }

    if (shadow == reuse) {
        return held;
    }

    jobject fresh = toolkitShadowObject(env);
    if (fresh == NULL) {
        shadowRelease(shadow);
        return NULL;
    }
    setNativeId(env, fresh, (jlong) (intptr_t) shadow);

    return fresh;
}

/**
 * One step of an animation applied to the whole model rather than to the groups a label names.
 *
 * The client drives a model with no skeleton this way, and it is also what moves a model into
 * place before its shadow is asked for. The steps that fade a face or move a particle are not
 * here, for the same reason they are not among the steps that name a label.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_animateAll(JNIEnv *env, jobject self, jint step, jint x, jint y, jint z) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    if (step == PIVOT_AT) {
        float gathered[3] = {0.0f, 0.0f, 0.0f};

        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            const float *at = vertexAt(model, vertex);
            for (int lane = 0; lane < 3; lane++) {
                gathered[lane] += at[lane];
            }
        }

        int places[3] = {x, y, z};
        for (int lane = 0; lane < 3; lane++) {
            model->pivot[lane] = model->vertexCount <= 0
                ? (float) places[lane]
                : gathered[lane] / (float) model->vertexCount + (float) places[lane];
        }
    } else if (step == MOVE_BY) {
        float *uniqueVerts = sbufEnsureUnique(model->vertices);
        if (uniqueVerts == NULL) {
            return;
        }
        model->vertices = uniqueVerts;
        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            float *at = vertexAt(model, vertex);
            at[ACROSS] += (float) x;
            at[UPRIGHT] += (float) y;
            at[AWAY] += (float) z;
        }
    } else if (step == TURN_BY) {
        float *uniqueVerts = sbufEnsureUnique(model->vertices);
        if (uniqueVerts == NULL) {
            return;
        }
        model->vertices = uniqueVerts;
        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            float *at = vertexAt(model, vertex);

            for (int lane = 0; lane < 3; lane++) {
                at[lane] -= model->pivot[lane];
            }

            turnAboutPivot(at, x, y, z, 0);

            for (int lane = 0; lane < 3; lane++) {
                at[lane] += model->pivot[lane];
            }
        }
    } else if (step == STRETCH_BY) {
        float *uniqueVerts = sbufEnsureUnique(model->vertices);
        if (uniqueVerts == NULL) {
            return;
        }
        model->vertices = uniqueVerts;
        float scale[3] = {(float) x, (float) y, (float) z};

        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            float *at = vertexAt(model, vertex);

            for (int lane = 0; lane < 3; lane++) {
                at[lane] = (at[lane] - model->pivot[lane]) * scale[lane] * OVER_STRETCH
                    + model->pivot[lane];
            }
        }
    } else if (step >= 8 && step <= 10 && model->billboards != NULL) {
        Billboard *uniqueBb = sbufEnsureUnique(model->billboards);
        if (uniqueBb == NULL) {
            return;
        }
        model->billboards = uniqueBb;
        for (int b = 0; b < model->billboardCount; b++) {
            Billboard *bb = &model->billboards[b];
            if (step == 8) {
                bb->offsetX += (float) x;
                bb->offsetY += (float) y;
            } else if (step == 9) {
                bb->angle += x;
            } else if (step == 10) {
                bb->scaleX = ((float) x * bb->scaleX) / 128.0f;
                bb->scaleY = ((float) y * bb->scaleY) / 128.0f;
            }
        }
    }
}

/**
 * How a model is made to sit on the ground under it.
 *
 * A model is built standing on a flat floor. The world is not flat, so the client names one of
 * these and the model is bent to fit before it is drawn.
 */
enum {
    STANDS_ON_THE_FLOOR = 1,
    LEANS_TOWARDS_THE_FLOOR = 2,
    TILTS_WITH_THE_FLOOR = 3,
    HANGS_FROM_THE_CEILING = 4,
    REACHES_FLOOR_TO_CEILING = 5
};

/**
 * What the model has to have been built to allow before it can be made to fit the ground: to be
 * moved up and down for most ways of fitting, and to be turned about as well for the one that
 * tilts the whole model.
 */
enum { MAY_BE_RAISED = MAY_CHANGE_Y };
enum { MAY_BE_TILTED = MAY_CHANGE_X | MAY_CHANGE_Y | MAY_CHANGE_Z };

/**
 * How many of the client's angles make a whole turn, and how many make a half of one.
 */
enum { ANGLES_PER_TURN = 0x4000, ANGLES_PER_HALF_TURN = ANGLES_PER_TURN / 2 };

/**
 * How the client packs the four numbers that go with tilting a model to the ground into one.
 *
 * The patch it reads the slope over is given in quarter units each way, and the two angles it
 * will allow are given as a part of a whole turn in two hundred and fifty sixths.
 */
enum { PATCH_STEP = 4, ANGLE_STEP = ANGLES_PER_TURN / 256 };

/**
 * What the part of the way up the model is held out of when the client says how far up the
 * bending towards the ground reaches.
 */
enum { REACH_WHOLE = 1 << 16 };

/**
 * What the part of the way up the model is held out of while it is stretched to reach a ceiling.
 *
 * The part is taken back out by a shift rather than a divide, because a vertex below the middle
 * of the model counts as a negative part and the two round such a number different ways.
 */
enum { STRETCH_SHIFT = 8, STRETCH_WHOLE = 1 << STRETCH_SHIFT };

/**
 * Turns an angle in radians into the client's own measure, where a whole turn is sixteen
 * thousand three hundred and eighty four.
 */
static const double ANGLES_PER_RADIAN = (double) ANGLES_PER_TURN / (2.0 * M_PI);

/**
 * Whether the vertex is one the faces are built from, which are the ones that are fitted to the
 * ground without first being checked for standing over it.
 *
 * The vertices past that point carry billboards and particles, which the client puts wherever it
 * likes, so those are only fitted where they do stand over the ground.
 */
static int onTheGround(const void *ground, int x, int z) {
    int tileX = x >> groundTileShift(ground);
    int tileZ = z >> groundTileShift(ground);

    return tileX >= 0 && tileX < groundSizeX(ground)
        && tileZ >= 0 && tileZ < groundSizeZ(ground);
}

/**
 * Raises every vertex by however far the ground under it stands above the height the model was
 * put down at, so that a model built flat follows the slope it stands on.
 */
static void followGround(Model *model, const void *ground, int x, int y, int z, int lift) {
    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        float *at = vertexAt(model, vertex);
        int across = (int) at[ACROSS] + x;
        int along = (int) at[AWAY] + z;

        if (vertex >= model->maxVertex && !onTheGround(ground, across, along)) {
            continue;
        }

        at[UPRIGHT] += (float) (groundHeightBetween(ground, across, along) + lift - y);
    }
}

/**
 * Raises the lower part of the model towards the ground and leaves the rest of it where it is,
 * so that the foot of a thing follows the slope and its top stays upright.
 *
 * How far up the model the bending reaches is the number the client passes, counted against the
 * height of the model in sixty five thousand five hundred and thirty sixths.
 */
static void leanTowardsGround(Model *model, const void *ground, int reach,
                              int x, int y, int z) {
    if (reach == 0) {
        return;
    }
    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        float *at = vertexAt(model, vertex);
        int up = model->minY == 0
            ? 0
            : safeDiv((int) at[UPRIGHT] * REACH_WHOLE, model->minY);

        if (up >= reach) {
            continue;
        }

        int across = (int) at[ACROSS] + x;
        int along = (int) at[AWAY] + z;

        if (vertex >= model->maxVertex && !onTheGround(ground, across, along)) {
            continue;
        }

        int rise = groundHeightBetween(ground, across, along) - y;
        at[UPRIGHT] += (float) safeDiv(rise * (reach - up), reach);
    }
}

/**
 * Stretches the model to reach from the floor to the ceiling above it.
 */
static void reachCeiling(Model *model, const void *floor, const void *ceiling, int gap,
                         int height, int x, int y, int z) {
    (void) gap;
    if (height == 0 || floor == NULL || ceiling == NULL) {
        return;
    }
    for (int vertex = 0; vertex < model->vertexCount; vertex++) {
        float *at = vertexAt(model, vertex);
        int across = (int) at[ACROSS] + x;
        int along = (int) at[AWAY] + z;

        if (vertex >= model->maxVertex && !onTheGround(floor, across, along)) {
            continue;
        }

        int under = groundHeightBetween(floor, across, along);
        int over = groundHeightBetween(ceiling, across, along);
        int room = under - over;

        int part = safeDiv((int) at[UPRIGHT] * STRETCH_WHOLE, height);
        at[UPRIGHT] = (float) (((part * room) >> STRETCH_SHIFT) - (y - under));
    }
}

/**
 * Tilts the whole model to lie along the slope it stands on, rather than bending it.
 *
 * The slope is read from the ground at the four corners of a patch the size the client names, and
 * the model is turned about both level axes by as much of that slope as the client allows and
 * then raised onto it.
 */
static void tiltWithGround(Model *model, const void *ground, int y, int mostAcross,
                           int x, int width, int z, int depth, int mostAlong) {
    int nearLeft = groundHeightBetween(ground, x - width / 2, z - depth / 2);
    int nearRight = groundHeightBetween(ground, x + width / 2, z - depth / 2);
    int farLeft = groundHeightBetween(ground, x - width / 2, z + depth / 2);
    int farRight = groundHeightBetween(ground, x + width / 2, z + depth / 2);

    int alongHigh = nearRight > nearLeft ? nearLeft : nearRight;
    int alongLow = farRight <= farLeft ? farRight : farLeft;
    int acrossLow = nearRight >= farRight ? farRight : nearRight;
    int acrossHigh = farLeft > nearLeft ? nearLeft : farLeft;

    if (depth != 0) {
        int angle = (int) (atan2((double) (alongHigh - alongLow), (double) depth)
            * ANGLES_PER_RADIAN) & (ANGLES_PER_TURN - 1);

        if (angle != 0) {
            if (mostAcross != 0) {
                if (angle > ANGLES_PER_HALF_TURN) {
                    int least = ANGLES_PER_TURN - mostAcross;
                    if (angle < least) {
                        angle = least;
                    }
                } else if (mostAcross < angle) {
                    angle = mostAcross;
                }
            }

            turn(model, angle, AWAY, UPRIGHT);
            geometryChanged(model);
        }
    }

    int rise = nearLeft + farRight;

    if (width != 0) {
        int angle = (int) (atan2((double) (acrossHigh - acrossLow), (double) width)
            * ANGLES_PER_RADIAN) & (ANGLES_PER_TURN - 1);

        if (angle != 0) {
            if (mostAlong != 0) {
                if (angle > ANGLES_PER_HALF_TURN) {
                    int least = ANGLES_PER_TURN - mostAlong;
                    if (least > angle) {
                        angle = least;
                    }
                } else if (angle > mostAlong) {
                    angle = mostAlong;
                }
            }

            turn(model, angle, ACROSS, UPRIGHT);
            geometryChanged(model);
        }
    }

    if (rise > nearRight + farLeft) {
        rise = farLeft + nearRight;
    }

    rise = (rise >> 1) - y;
    if (rise != 0) {
        for (int vertex = 0; vertex < model->vertexCount; vertex++) {
            vertexAt(model, vertex)[UPRIGHT] += (float) rise;
        }
    }
}

/**
 * Whether the whole model stands over ground that is there, which everything but hanging from a
 * ceiling asks before it fits the model to anything.
 */
static int boxIsOverGround(const Model *model, const void *ground, int x, int z) {
    int size = groundTileSize(ground);
    int shift = groundTileShift(ground);

    return x + model->minX >= 0
        && ((x + model->maxX + size) >> shift) < groundSizeX(ground)
        && z + model->minZ >= 0
        && ((z + model->maxZ + size) >> shift) < groundSizeZ(ground);
}

/**
 * Whether the ground under the model is flat at the height it was put down at, in which case
 * there is nothing to fit it to.
 */
static int groundIsAlreadyFlat(const Model *model, const void *ground, int x, int y, int z) {
    int size = groundTileSize(ground);
    int shift = groundTileShift(ground);

    int left = (x + model->minX) >> shift;
    int right = (x + model->maxX + size - 1) >> shift;
    int near = (z + model->minZ) >> shift;
    int far = (z + model->maxZ + size - 1) >> shift;

    return groundHeightAt(ground, left, near) == y
        && groundHeightAt(ground, right, near) == y
        && groundHeightAt(ground, left, far) == y
        && groundHeightAt(ground, right, far) == y;
}

/**
 * Fits the model to the ground it has been put down on.
 *
 * The client names one of several ways of fitting and a number that goes with it, and hands over
 * the ground below and, where there is one, the ground above.
 */
JNIEXPORT void JNICALL Java_sw3d_Model_fitToGround(JNIEnv *env, jobject self, jint way, jint amount,
                                 jobject below, jobject above, jint x, jint y, jint z) {
    Model *model = modelOf(env, self);
    if (model == NULL || model->vertices == NULL) {
        return;
    }

    int wanted = way == TILTS_WITH_THE_FLOOR ? MAY_BE_TILTED : MAY_BE_RAISED;
    if (!allowed(env, model, wanted)) {
        return;
    }

    const void *floor = (const void *) (intptr_t) nativeIdOf(env, below);
    const void *ceiling = above == NULL
        ? NULL
        : (const void *) (intptr_t) nativeIdOf(env, above);

    if (floor == NULL) {
        return;
    }

    measureIfNeeded(model);

    int hanging = way == HANGS_FROM_THE_CEILING || way == REACHES_FLOOR_TO_CEILING;

    if (!hanging && !boxIsOverGround(model, floor, x, z)) {
        return;
    }

    if (hanging) {
        if (ceiling == NULL || !boxIsOverGround(model, ceiling, x, z)) {
            return;
        }
    } else if (groundIsAlreadyFlat(model, floor, x, y, z)) {
        return;
    }

    float *uniqueVerts = sbufEnsureUnique(model->vertices);
    if (uniqueVerts == NULL) {
        return;
    }
    model->vertices = uniqueVerts;

    if (way == STANDS_ON_THE_FLOOR) {
        followGround(model, floor, x, y, z, 0);
    } else if (way == LEANS_TOWARDS_THE_FLOOR) {
        leanTowardsGround(model, floor, amount, x, y, z);
    } else if (way == TILTS_WITH_THE_FLOOR) {
        int width = (amount & 0xff) * PATCH_STEP;
        int depth = ((amount >> 8) & 0xff) * PATCH_STEP;
        int mostAcross = ((amount >> 16) & 0xff) * ANGLE_STEP;
        int mostAlong = ((amount >> 24) & 0xff) * ANGLE_STEP;

        int size = groundTileSize(floor);
        int shift = groundTileShift(floor);

        if (x - (width >> 1) < 0 || x + (width >> 1) + size >= groundSizeX(floor) << shift
            || z - (depth >> 1) < 0 || z + (depth >> 1) + size >= groundSizeZ(floor) << shift) {
            return;
        }

        tiltWithGround(model, floor, y, mostAcross, x, width, z, depth, mostAlong);
    } else if (way == HANGS_FROM_THE_CEILING) {
        followGround(model, ceiling, x, y, z, model->maxY - model->minY);
    } else if (way == REACHES_FLOOR_TO_CEILING) {
        int height = model->maxY - model->minY;
        if (height != 0) {
            reachCeiling(model, floor, ceiling, amount, height, x, y, z);
        }
    }

    geometryChanged(model);
}

/**
 * How much of a face the client asked to be drawn through what is behind it, counted the other
 * way round: nothing means the face is solid and the most means it is not there at all.
 */
int modelFaceAlpha(const void *handle, int face) {
    const Model *model = handle;
    if (model->faceAlpha == NULL) {
        return 0;
    }

    return (unsigned char) model->faceAlpha[face];
}

int modelMirrored(const void *handle) {
    const Model *model = handle;
    return model != NULL && model->mirrored;
}

int modelHasAlpha(const void *handle) {
    const Model *model = handle;
    return model != NULL && model->faceAlpha != NULL;
}

const signed char *modelFaceAlphaArray(const void *handle) {
    const Model *model = handle;
    return model != NULL ? model->faceAlpha : NULL;
}

const signed char *modelShadingTypeArray(const void *handle) {
    const Model *model = handle;
    return model != NULL ? model->shadingType : NULL;
}

const int *modelFaceBillboardArray(const void *handle) {
    const Model *model = handle;
    return model != NULL ? model->faceBillboard : NULL;
}

/*
 * The renderer the toolkit object stands in front of.
 *
 * There is one of it. The toolkit carries no handle, so the state lives here, and a client that
 * builds several toolkits is driving the same renderer through each of them.
 */

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef __wasm_simd128__
#include <wasm_simd128.h>
#endif

#include "sw3d.h"

Raster raster;

#ifndef SW3D_WASM
/**
 * How many parts of the renderer may be switched off at once, which is as many as there are names
 * anywhere in the toolkit with room to spare. A name asked for beyond this is answered by reading
 * the environment again every time it is asked, and some of them are asked once a pixel.
 */
enum { SWITCHES = 24 };

int switchedOff(const char *name) {
    static const char *asked[SWITCHES];
    static int answer[SWITCHES];
    static int known;

    for (int at = 0; at < known; at++) {
        if (strcmp(asked[at], name) == 0) {
            return answer[at];
        }
    }

    const char *said = getenv(name);
    int off = said != NULL && said[0] != '\0' && strcmp(said, "0") != 0;

    /*
     * Each switch that is on says so the first time it is asked about. A switch reaches the client
     * through the shell that starts the build, the build daemon and the process the daemon starts,
     * and any of the three can drop it on the way. Without this, a run made to answer a question
     * about a switched renderer can measure the unswitched one and look like an answer.
     */
    if (off) {
        fprintf(stderr, "sw3d: %s is on\n", name);
    }

    if (known < SWITCHES) {
        asked[known] = name;
        answer[known] = off;
        known++;
    }

    return off;
}
#endif

void rasterResetClip(void) {
    raster.clipLeft = 0;
    raster.clipTop = 0;
    raster.clipRight = raster.width;
    raster.clipBottom = raster.height;
}

void rasterUse(uint32_t *pixels, int width, int height) {
    if (pixels == NULL || width <= 0 || height <= 0) {
        raster.pixels = NULL;
        raster.depths = NULL;
        raster.width = 0;
        raster.height = 0;
        rasterResetClip();
        return;
    }

    int64_t wanted64 = (int64_t) width * (int64_t) height;
    if (wanted64 <= 0 || wanted64 > (int64_t) 0x1fffffff) {
        raster.pixels = NULL;
        raster.depths = NULL;
        raster.width = 0;
        raster.height = 0;
        rasterResetClip();
        return;
    }
    int wanted = (int) wanted64;

    if (raster.depthRoom < wanted) {
        float *grown = realloc(raster.ownDepths, (size_t) wanted * sizeof(float));
        if (grown == NULL) {
            raster.pixels = NULL;
            raster.depths = NULL;
            raster.width = 0;
            raster.height = 0;
            rasterResetClip();
            return;
        }
        allocatedGrew((size_t) (wanted - raster.depthRoom) * sizeof(float));
        raster.ownDepths = grown;
        raster.depthRoom = wanted;
    }

    raster.pixels = pixels;
    raster.width = width;
    raster.height = height;
    rasterResetClip();
    raster.depths = raster.ownDepths;
    depthClear(0, 0, width, height, FURTHEST);
}

void rasterBorrow(uint32_t *pixels, float *depths, int width, int height) {
    raster.pixels = pixels;
    raster.depths = depths;
    raster.width = width;
    raster.height = height;
    rasterResetClip();
}

float *depthRow(int y) {
    return raster.depths + (size_t) y * (size_t) raster.width;
}

void depthClear(int left, int top, int width, int height, float value) {
    if (raster.depths == NULL) {
        return;
    }

    if (left < raster.clipLeft) {
        width -= raster.clipLeft - left;
        left = raster.clipLeft;
    }
    if (top < raster.clipTop) {
        height -= raster.clipTop - top;
        top = raster.clipTop;
    }
    if (left + width > raster.clipRight) {
        width = raster.clipRight - left;
    }
    if (top + height > raster.clipBottom) {
        height = raster.clipBottom - top;
    }

    if (width <= 0 || height <= 0) {
        return;
    }

#ifdef __wasm_simd128__
    v128_t v = wasm_f32x4_splat(value);
    for (int y = top; y < top + height; y++) {
        float *row = depthRow(y);
        int x = left;
        int end = left + width;
        for (; x + 4 <= end; x += 4) {
            wasm_v128_store(row + x, v);
        }
        for (; x < end; x++) {
            row[x] = value;
        }
    }
#else
    for (int y = top; y < top + height; y++) {
        float *row = depthRow(y);
        for (int x = left; x < left + width; x++) {
            row[x] = value;
        }
    }
#endif
}

/**
 * How much memory the toolkit is holding.
 *
 * The client watches this and drops what it can when it grows too large, so it is a count of what
 * the toolkit asked the system for rather than of what any one thing needs.
 */
static size_t allocated;

size_t allocatedSize(void) {
    return allocated;
}

void allocatedGrew(size_t bytes) {
    allocated += bytes;
}

void allocatedShrank(size_t bytes) {
    allocated = bytes > allocated ? 0 : allocated - bytes;
}

static int modelsBuilt;

void modelWasBuilt(void) {
    modelsBuilt++;
}

int modelsBuiltSinceAsked(void) {
    int count = modelsBuilt;
    modelsBuilt = 0;
    return count;
}

/**
 * Where the client wants the middle of the picture, and how wide a field it wants through it.
 * Nothing reads these yet; they are kept because every projection the toolkit does is relative
 * to them.
 */
static Projection view;

static float ambient;

static jlong camera;
static Sw3dMatrix cameraStorage;
/* A late finalizer can arrive after the client has created another toolkit. */
static unsigned int toolkitGeneration;

const Projection *projection(void) {
    return &view;
}

const void *cameraMatrix(void) {
    return (const void *) (intptr_t) camera;
}

/**
 * How far the sun leans over one unit of height, and how coarsely a shadow is drawn.
 */
static int leanAcross;
static int leanAlong;
static int shadowDownShift = 3;

/** What the client last asked for the recording of distance. Nothing reads it either. */
static int depthWriteAsked;

static Fog fog;

static void fogFromHere(void);
static void fogSaid(void);

static Underwater water;

/**
 * The colour the client last asked the distance to fade towards, and the one from before the
 * water went in, which coming back up puts back.
 *
 * The toolkit keeps a colour of its own and the rasteriser keeps the one it is drawing with, and
 * going under water changes only the first. The rasteriser reads the toolkit's colour when the
 * client sets a fade or moves the edges of the world, and at no other time, so everything drawn
 * under water is faded towards whatever the fade was set to above it.
 */
static uint32_t fogColourAsked;
static uint32_t fogColourAbove;

static Pool *modelPool;

static Sun light;

float globalAmbient(void) {
    return ambient;
}

const Sun *sun(void) {
    return &light;
}

/**
 * Sets the light everything is shaded by.
 *
 * The direction is stored with a length of one so that shading is a plain dot product later, and
 * the colour is split into its three bytes because that is how it is used.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setSun(JNIEnv *env, jobject self, jint colour, jfloat intensity,
                                   jfloat reverseIntensity, jfloat x, jfloat y, jfloat z) {
    (void) env;
    (void) self;

    light.red = (unsigned char) (colour >> 16);
    light.green = (unsigned char) (colour >> 8);
    light.blue = (unsigned char) colour;

    float length = sqrtf(x * x + y * y + z * z);
    float scale = 1.0f / length;

    light.x = x * scale;
    light.y = y * scale;
    light.z = z * scale;
    light.intensity = intensity;
    light.reverseIntensity = reverseIntensity;

    /*
     * How far the sun leans over one unit of height. A shadow is the model dropped straight down
     * and slid by this much for every unit it stood above the ground.
     */
    leanAcross = (int) (light.x * (float) SUN_LEAN_WHOLE / light.y);
    leanAlong = (int) (light.z * (float) SUN_LEAN_WHOLE / light.y);
}

int sunLeanAcross(void) {
    return leanAcross;
}

int sunLeanAlong(void) {
    return leanAlong;
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_init(JNIEnv *env, jobject self, jobject textures,
                                   jint a2, jint a3) {
    (void) textures;
    (void) a2;
    (void) a3;

    view.hasMatrix = 0;
    textureCacheReady(env, self, -1);
    toolkitReady(env, self);
    rasterUse(NULL, 0, 0);
}

/** 742 toolkit::toolkit takes the material count. Java registers their metrics immediately after construction. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_initMaterials(JNIEnv *env, jobject self, jobject textures,
        jint count, jint unused) {
    (void) textures;
    (void) unused;
    view.hasMatrix = 1;
    view.minDepth = 0.0f;
    view.maxDepth = 1.0f;
    fog.range = 255.0f;
    fog.colour = fogColourAsked = 0;
    textureCacheReady(env, self, count);
    toolkitReady(env, self);
    rasterUse(NULL, 0, 0);
}

/**
 * The toolkit object the client is driving, kept so that a native which has to hand a new object
 * back can ask the client to build one.
 */
static jobject client;
static jmethodID buildShadow;

void toolkitReady(JNIEnv *env, jobject self) {
    if (client != NULL) {
        (*env)->DeleteGlobalRef(env, client);
    }
    client = (*env)->NewGlobalRef(env, self);
    if (++toolkitGeneration == 0) ++toolkitGeneration;
    setNativeId(env, self, toolkitGeneration);

    jclass owner = (*env)->GetObjectClass(env, self);
    buildShadow = (*env)->GetMethodID(env, owner, "buildShadow", "()Ljava/lang/Object;");
    (*env)->DeleteLocalRef(env, owner);
}

/**
 * An empty shadow object for a native to fill in and hand back.
 *
 * Only the client knows which class a shadow is, so it builds one rather than this reaching for
 * the class by name.
 */
jobject toolkitShadowObject(JNIEnv *env) {
    if (client == NULL || buildShadow == NULL) {
        return NULL;
    }

    return (*env)->CallObjectMethod(env, client, buildShadow);
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setCamera(JNIEnv *env, jobject self, jlong matrix) {
    (void) env;
    (void) self;

    camera = matrix;
}

/** 742 toolkit::set_camera and set_projection both rebuild the world-space frustum planes. */
static void updateFrustum(void) {
    matrixCompose(&cameraStorage, &view.matrix, &view.worldToClip);
    for (int plane = 0; plane < 6; plane++) {
        float *p = view.planes[plane];
        float sign = (plane & 1) ? -1.0f : 1.0f;
        for (int row = 0; row < 4; row++) {
            const float *r = view.worldToClip.row[row];
            p[row] = r[3] + sign * r[plane / 2];
        }
        float length = sqrtf(p[0]*p[0] + p[1]*p[1] + p[2]*p[2]);
        if (length > 0.0f) {
            for (int row = 0; row < 4; row++) p[row] /= length;
        }
    }
}

/** 742 toolkit::set_camera copies the matrix. Java reuses its float array for later calls. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setViewMatrix(JNIEnv *env, jobject self, jfloatArray matrix) {
    (void) self;
    readSw3dMatrix(env, matrix, &cameraStorage);
    camera = (jlong) (intptr_t) &cameraStorage;
    updateFrustum();
}

/** 742 Matrix_c::ExtractFrustumPlanes normalizes the near and far planes extracted from Z and W. */
static float projectionPlaneDistance(const Sw3dMatrix *matrix, float sign) {
    float x = matrix->row[0][3] + sign * matrix->row[0][2];
    float y = matrix->row[1][3] + sign * matrix->row[1][2];
    float z = matrix->row[2][3] + sign * matrix->row[2][2];
    float w = matrix->row[3][3] + sign * matrix->row[3][2];
    return w / sqrtf(x*x + y*y + z*z);
}

/** 742 toolkit::set_projection retains the complete matrix for perspective and orthographic draws. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setProjectionMatrix(JNIEnv *env, jobject self, jfloatArray matrix) {
    (void) self;
    readSw3dMatrix(env, matrix, &view.matrix);
    updateFrustum();
    view.near = -projectionPlaneDistance(&view.matrix, 1.0f);
    view.far = projectionPlaneDistance(&view.matrix, -1.0f);
    view.scaleX = view.halfWidth * view.matrix.row[0][0];
    view.scaleY = view.halfHeight * view.matrix.row[1][1];
    fogFromHere();
}

static int viewportX = 0;
static int viewportY = 0;
static int viewportW = 0;
static int viewportH = 0;

/** 742 Rasterizer_n::SetViewport maps normalized coordinates into the requested pixel rectangle. */
static void setViewport(int x, int y, int width, int height) {
    viewportX = x;
    viewportY = y;
    viewportW = width;
    viewportH = height;
    view.halfWidth = width * 0.5f;
    view.halfHeight = height * 0.5f;
    view.centreX = x + view.halfWidth;
    view.centreY = y + view.halfHeight;
    view.scaleX = view.halfWidth * view.matrix.row[0][0];
    view.scaleY = view.halfHeight * view.matrix.row[1][1];
    view.leftEdge = x - view.centreX;
    view.topEdge = y - view.centreY;
    view.rightEdge = view.halfWidth;
    view.bottomEdge = view.halfHeight;
}

/** 742 Java_ja_A changes the viewport rectangle and retains its depth interval. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setViewport(JNIEnv *env, jobject self, jint x, jint y, jint w, jint h) {
    (void) env;
    (void) self;
    setViewport(x, y, w, h);
}

/** 669..679: reads back the current viewport rectangle [x, y, width, height]. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_getViewport(JNIEnv *env, jobject self, jintArray bounds) {
    (void) self;
    if (bounds == NULL) {
        return;
    }
    jint out[4] = { viewportX, viewportY, viewportW, viewportH };
    (*env)->SetIntArrayRegion(env, bounds, 0, 4, out);
}

/** 742 toolkit::resetviewport uses the current framebuffer's dimensions, including offscreen targets. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_resetViewport(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;
    setViewport(0, 0, raster.width, raster.height);
}

/** 742 Java_ja_GA changes only the depth interval in Rasterizer_n::Viewport_s. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setViewportDepthRange(JNIEnv *env, jobject self, jfloat min, jfloat max) {
    (void) env;
    (void) self;
    view.minDepth = min;
    view.maxDepth = max;
}

/**
 * Points the renderer at the surface it should draw into, or at nothing when the client takes
 * its canvas away.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setSurface(JNIEnv *env, jobject self, jobject canvas) {
    (void) self;

    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, canvas);
    if (surface == NULL) {
        rasterUse(NULL, 0, 0);
    } else {
        int w = surfaceWidth(surface);
        int h = surfaceHeight(surface);
        rasterUse(surfacePixels(surface), w, h);
        projectionMiddled(w, h);
    }
}

/**
 * Opens the clip over the whole buffer again.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_resetClipping(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    rasterResetClip();
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setProjection(JNIEnv *env, jobject self, jint x, jint y,
                                   jint width, jint height) {
    (void) env;
    (void) self;

    view.centreX = (float) x;
    view.centreY = (float) y;
    view.scaleX = (float) width;
    view.scaleY = (float) height;

    view.leftEdge = (float) raster.clipLeft - view.centreX;
    view.rightEdge = (float) raster.clipRight - view.centreX;
    view.topEdge = (float) raster.clipTop - view.centreY;
    view.bottomEdge = (float) raster.clipBottom - view.centreY;
}

/**
 * How close and how far a thing may be before it is cut away. Nothing is drawn until the client
 * has said, and it does not complain when it has not.
 */
void projectionMiddled(int width, int height) {
    if (view.hasMatrix) {
        setViewport(0, 0, width, height);
        return;
    }
    view.centreX = (float) (width >> 1);
    view.centreY = (float) (height >> 1);

    view.leftEdge = 0.0f - view.centreX;
    view.rightEdge = (float) width - view.centreX;
    view.topEdge = 0.0f - view.centreY;
    view.bottomEdge = (float) height - view.centreY;
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setDepthRange(JNIEnv *env, jobject self, jint near, jint far) {
    (void) env;
    (void) self;

    view.near = (float) near;
    view.far = (float) far;
    fog.colour = fogColourAsked;
    fogFromHere();
}

/** How close a thing may come before it is cut away, back as the whole number it started as. */
JNIEXPORT jint JNICALL Java_sw3d_Toolkit_getNear(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    return (jint) view.near;
}

JNIEXPORT jint JNICALL Java_sw3d_Toolkit_getFar(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    return (jint) view.far;
}

JNIEXPORT jint JNICALL Java_sw3d_Toolkit_getUsedMemory(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    return (jint) allocatedSize();
}

JNIEXPORT jint JNICALL Java_sw3d_Toolkit_getDrawnPrimitives(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    return modelsBuiltSinceAsked();
}

/**
 * How many faces were drawn, which the client shows in its own count of what a frame cost.
 *
 * The toolkit this replaces never counted them and answers nothing, so the client's count has
 * always read zero on this renderer. That is kept.
 */
JNIEXPORT jint JNICALL Java_sw3d_Toolkit_getDrawnTriangles(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    return 0;
}

/**
 * Moves everything already drawn, and how far away it all is, by a whole number of pixels.
 *
 * Both buffers are moved together and nothing is put in the room left behind, so the client
 * draws over that itself. A move of one row plus a few columns is one move of the whole buffer
 * rather than a move per row, which is why this takes a distance rather than a rectangle.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_scroll(JNIEnv *env, jobject self, jint x, jint y) {
    (void) env;
    (void) self;

    if (raster.pixels == NULL || raster.width <= 0 || raster.height <= 0) {
        return;
    }

    int64_t shift64 = (int64_t) y * (int64_t) raster.width + (int64_t) x;
    int64_t held64 = (int64_t) raster.width * (int64_t) raster.height;
    if (shift64 == 0 || shift64 >= held64 || shift64 <= -held64) {
        return;
    }
    int shift = (int) shift64;
    int held = (int) held64;

    if (shift > 0) {
        int count = held - shift;
        for (int at = count - 1; at >= 0; at--) {
            raster.pixels[at + shift] = raster.pixels[at];
            if (raster.depths != NULL) {
                raster.depths[at + shift] = raster.depths[at];
            }
        }
    } else if (shift < 0) {
        int count = held + shift;
        for (int at = 0; at < count; at++) {
            raster.pixels[at] = raster.pixels[at - shift];
            if (raster.depths != NULL) {
                raster.depths[at] = raster.depths[at - shift];
            }
        }
    }
}

/**
 * Narrows what may be drawn on. It only ever narrows: a rectangle wider than the one already set
 * leaves that one alone. Opening it again is what resetting the clip is for.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_narrowClipping(JNIEnv *env, jobject self, jint left, jint top,
                                  jint right, jint bottom) {
    (void) env;
    (void) self;

    if (raster.clipLeft < left) {
        raster.clipLeft = left;
    }
    if (raster.clipTop < top) {
        raster.clipTop = top;
    }
    if (raster.clipRight > right) {
        raster.clipRight = right;
    }
    if (raster.clipBottom > bottom) {
        raster.clipBottom = bottom;
    }
}

/**
 * Whether a face that is drawn records how far away it is.
 *
 * The client asks for this and the software renderer does not answer: it records the distance of
 * everything it draws, whichever way the flag is set. The flag is kept because the client can ask
 * for it back, and for no other reason.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setDepthWrite(JNIEnv *env, jobject self, jboolean write) {
    (void) env;
    (void) self;

    depthWriteAsked = write == JNI_TRUE;
}

/**
 * Forgets how far away everything is, over the whole buffer.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_clearDepth(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    depthClear(0, 0, raster.width, raster.height, FURTHEST);
}

/**
 * Moves everything already drawn in a rectangle further away, by a distance the client gives.
 *
 * The client draws the world from above by scrolling what it drew last frame and filling in only
 * the strip that came into view. When the camera rises or falls, everything it kept was recorded
 * against a camera at the old height, so rather than draw it all again the client says how far
 * the camera moved and every distance in the rectangle moves with it.
 *
 * The rectangle is walked with its own width taken as the width of the buffer, so the first
 * distance touched is not the one at the corner the client named unless the rectangle is the full
 * width. The client only ever asks for the full width. This is kept on purpose, do not correct
 * it.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_offsetDepth(JNIEnv *env, jobject self, jint x, jint y, jint width,
                                  jint height, jdouble away) {
    (void) env;
    (void) self;

    if (raster.depths == NULL || raster.width <= 0 || raster.height <= 0 || width <= 0 || height <= 0) {
        return;
    }

    const Projection *view = projection();
    float span = view->far - view->near;
    if (span == 0.0f) {
        return;
    }
    float step = (float) away / span;

    int64_t total = (int64_t) raster.width * (int64_t) raster.height;
    int64_t rowBase = (int64_t) y * (int64_t) width + (int64_t) x;

    for (int row = 0; row < height; row++) {
        int64_t lo = rowBase < 0 ? -rowBase : 0;
        int64_t hi = rowBase + (int64_t) width > total ? total - rowBase : (int64_t) width;
        if (lo < hi) {
            float *at = raster.depths + rowBase;
            for (int64_t column = lo; column < hi; column++) {
                at[column] += step;
            }
        }
        rowBase += raster.width;
    }
}

/**
 * The colour the distance fades everything towards, and how far away the fade is complete. The
 * client offers a third number that the toolkit has never read.
 */
/**
 * Works out where the fade begins as a depth, from how far away it is complete.
 *
 * A depth is not how far away a thing is: it is what the projection leaves once the distance has
 * been divided out, so the distance the client names has to be put through the same projection
 * before a corner's depth can be weighed against it. A fade that is complete at the far edge of
 * the world begins at the far edge, which leaves nothing before it and fades nothing.
 */
/**
 * Says what the distance fade has been worked out to be, whenever any of it moves.
 *
 * A fade that begins beyond the far edge of the world runs backwards: what is near is taken wholly
 * to the fog's colour and what is far is left alone. Nothing on the screen says which way round it
 * is, so the numbers are printed rather than guessed at.
 */
static void fogSaid(void) {
#ifdef SW3D_WASM
    return;
#else
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_FOG_TALLY") != NULL;
    }

    if (!listening) {
        return;
    }

    static uint32_t saidColour;
    static float saidRange;
    static float saidNear;
    static float saidFar;
    static int said;

    if (said && saidColour == fog.colour && saidRange == fog.range && saidNear == view.near
        && saidFar == view.far) {
        return;
    }

    saidColour = fog.colour;
    saidRange = fog.range;
    saidNear = view.near;
    saidFar = view.far;
    said = 1;

    fprintf(stderr, "sw3d fog: towards %08x, complete at %.1f, near %.1f far %.1f,"
            " begins at depth %.6f, over the rest %.4f\n",
            fog.colour, (double) fog.range, (double) view.near, (double) view.far,
            (double) fog.from, (double) fog.overRest);
    fflush(stderr);
#endif
}

static void fogFromHere(void) {
    float begins = view.far - fog.range;
    if (view.hasMatrix) {
        /* 742 toolkit::set_fog projects (0,0,far-range) and applies the current viewport. */
        float z = begins * view.matrix.row[2][2] + view.matrix.row[3][2];
        float w = begins * view.matrix.row[2][3] + view.matrix.row[3][3];
        float ndc = z / w;
        if (signbit(z)) ndc = -fabsf(ndc);
        float half = (view.maxDepth - view.minDepth) * 0.5f;
        fog.from = ndc * half + (view.minDepth + half);
    } else {
        float between = (view.far - view.near) * begins;
        fog.from = between == 0.0f ? 1.0f : (begins * view.far - view.far * view.near) / between;
    }

    float rest = 1.0f - fog.from;
    fog.overRest = rest == 0.0f ? 0.0f : 1.0f / rest;

    fogSaid();
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setFog(JNIEnv *env, jobject self, jint colour, jint range, jint offset) {
    (void) env;
    (void) self;
    (void) offset;

    fogColourAsked = (uint32_t) colour;
    fog.colour = fogColourAsked;
    fog.range = range < 0 ? 0.0f : (float) range;
    fogFromHere();
}

const Fog *distanceFog(void) {
    return &fog;
}

/**
 * How finely a shadow is drawn, as the number of places a world distance is shifted down by to
 * reach the resolution asked for.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setShadowResolution(JNIEnv *env, jobject self, jint resolution) {
    (void) env;
    (void) self;

    shadowDownShift = 0;
    for (int left = resolution; left > 1; left >>= 1) {
        shadowDownShift++;
    }
}

int shadowShift(void) {
    return shadowDownShift;
}

/**
 * Lets the toolkit catch up on what it puts off, which is moving every texture that slides.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_service(JNIEnv *env, jobject self, jint time) {
    (void) env;
    (void) self;

    textureCacheService(time);
}

/**
 * Splits a colour into one channel per lane, each held at 256 times its value.
 *
 * The water fades towards this colour, and the fade is worked out in the same scale the rest of
 * the shading is, so the channels are lifted here once rather than at every pixel.
 */
/**
 * What the water fades everything towards, which is a red nothing in the world is, when the
 * client is started with SW3D_WATER_RED set.
 *
 * Everything drawn while the eye is told it is looking through water then goes red by however far
 * it has faded, and nothing else in the picture moves. That says which part of the picture the
 * pass through water drew and how far each part of it faded, and both are otherwise guesswork
 * from the outside.
 */
static uint32_t wateredRed(uint32_t colour) {
#ifdef SW3D_WASM
    return colour;
#else
    static int listening = -1;
    if (listening == -1) {
        listening = getenv("SW3D_WATER_RED") != NULL;
    }

    return listening ? 0xFF0000u : colour;
#endif
}

static void towardsColour(uint32_t colour, float *into) {
    for (int channel = 0; channel < 4; channel++) {
        into[channel] = (float) (((colour >> (channel * 8)) & 0xff) << 8);
    }
}

#ifdef SW3D_WASM
static void waterAsked(const char *what, int first, int second, int third, int fourth) {
    (void) what; (void) first; (void) second; (void) third; (void) fourth;
}

static void waterCounted(const char *what, int tiles, int triangles, int standing) {
    (void) what; (void) tiles; (void) triangles; (void) standing;
}
#else
/**
 * Says once what the client asked for about water, when it is started with SW3D_WATER set.
 *
 * What the client asks for is the only thing that says which of the numbers it hands over the
 * toolkit has to read, and the harness can only ask for what somebody thought to ask for.
 *
 * Each different thing is said once and then not again. A run of the client draws fifty frames a
 * second and every one of them asks the same questions, so a line said once for each answer
 * rather than once for each frame is the difference between a reading and a wall of text. When
 * there is no room left to remember an answer, one line says so and the rest are dropped.
 */
enum { WATER_KEPT = 16 };

static int waterSaid(const char *what, int first, int second, int third, int fourth) {
    static int listening = -1;
    if (listening == -1) {
        listening = switchedOff("SW3D_WATER");
    }

    if (!listening) {
        return 0;
    }

    static struct { const char *what; int numbers[4]; } seen[WATER_KEPT];
    static int count;
    static int overflowed;

    for (int at = 0; at < count; at++) {
        if (seen[at].what == what && seen[at].numbers[0] == first
            && seen[at].numbers[1] == second && seen[at].numbers[2] == third
            && seen[at].numbers[3] == fourth) {
            return 0;
        }
    }

    if (count >= WATER_KEPT) {
        if (!overflowed) {
            overflowed = 1;
            fprintf(stderr, "sw3d water: and more besides\n");
        }
        return 0;
    }

    seen[count].what = what;
    seen[count].numbers[0] = first;
    seen[count].numbers[1] = second;
    seen[count].numbers[2] = third;
    seen[count].numbers[3] = fourth;
    count++;
    return 1;
}

static void waterAsked(const char *what, int first, int second, int third, int fourth) {
    if (waterSaid(what, first, second, third, fourth)) {
        fprintf(stderr, "sw3d water: %s %d, colour %06x, %d, %d\n",
                what, first, (unsigned) second & 0xFFFFFF, third, fourth);
    }
}

/**
 * Says how much of a frame the water touched: how many tiles the client gave water to, how many
 * triangles were drawn while the eye was told it was looking through water, and how many of those
 * belonged to something standing on the ground rather than to the ground itself.
 */
static void waterCounted(const char *what, int tiles, int triangles, int standing) {
    int least = wateredHundredths(0);
    int most = wateredHundredths(1);

    if (waterSaid(what, tiles, triangles, standing, least * 1000 + most)) {
        fprintf(stderr, "sw3d water: %s: %d tiles given water, %d triangles through water,"
                " %d of them standing on it, corners carried %d to %d hundredths of it,"
                " %d tiles had depths and no water, %d carried water above it\n",
                what, tiles, triangles, standing, least, most, (int) wateredTilesDried(),
                (int) wateredTilesAbove());
    }
}
#endif

/**
 * Starts drawing everything as though it were seen through water.
 *
 * The fog colour the water wants goes in over the one above it, which coming back up puts back.
 * The rasteriser is not told about the new colour here, so the distance fade keeps the colour it
 * had until something else sets one. That is how this behaves and it is kept.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_enterWater(JNIEnv *env, jobject self, jint surface, jint colour, jint depth,
                                   jint bias) {
    (void) env;
    (void) self;
    (void) bias;

    waterAsked("through water", surface, colour, depth, bias);
    throughWaterReset();

    /*
     * The counts are of the pass through water and of nothing else. The client draws the ground
     * twice, once for what is under the water and once for what is above it, and a count that ran
     * from one pass to the next reported half of each.
     */
    wateredTilesReset();

    fogColourAbove = fogColourAsked;
    fogColourAsked = (uint32_t) colour;

    water.under = 1;
    water.surface = (float) surface;
    water.perDepth = -1.0F / (float) depth;
    towardsColour(wateredRed((uint32_t) colour), water.towards);
}

/**
 * Moves the water the eye is already under, which the client does as the eye rises and falls.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_moveWater(JNIEnv *env, jobject self, jint surface, jint colour, jint depth,
                                   jint bias) {
    (void) env;
    (void) self;
    (void) bias;

    fogColourAsked = (uint32_t) colour;

    water.surface = (float) surface;
    water.perDepth = -1.0F / (float) depth;
    towardsColour(wateredRed((uint32_t) colour), water.towards);
}

/**
 * Stops drawing everything as though it were seen through water.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_leaveWater(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;

    waterCounted("a frame", (int) wateredTilesPainted(), (int) throughWaterFilled(),
            (int) throughWaterFilledStanding());
    wateredTilesReset();

    fogColourAsked = fogColourAbove;
    water.under = 0;
}

const Underwater *underwater(void) {
    return &water;
}

void underwaterTileDrawn(uint32_t colour) {
    towardsColour(wateredRed(colour), water.towards);
}

/**
 * Draws a piece of ground. The toolkit this replaces does nothing here, and the client draws its
 * ground through the ground natives instead.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_drawTileShape(JNIEnv *env, jobject self, jint x, jint y, jint width,
                                  jint height, jint overlay, jint underlay, jbyteArray shape,
                                  jint size, jint mode) {
    (void) env;
    (void) self;
    (void) x;
    (void) y;
    (void) width;
    (void) height;
    (void) overlay;
    (void) underlay;
    (void) shape;
    (void) size;
    (void) mode;
}

/**
 * The pool a model's geometry is taken from.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setPool(JNIEnv *env, jobject self, jobject pool) {
    (void) self;

    modelPool = (Pool *) (intptr_t) nativeIdOf(env, pool);
}

Pool *modelPoolInUse(void) {
    return modelPool;
}

/**
 * Lets go of everything the toolkit holds. The client calls this when it is shutting down and
 * when it is changing which toolkit it draws through.
 */
static void releaseEverything(JNIEnv *env) {
    free(raster.ownDepths);
    raster.ownDepths = NULL;
    raster.depths = NULL;
    raster.depthRoom = 0;
    rasterUse(NULL, 0, 0);
    camera = 0;
    modelPool = NULL;
    memset(&view, 0, sizeof view);
    textureCacheRelease(env);
    if (client != NULL) (*env)->DeleteGlobalRef(env, client);
    client = NULL;
    buildShadow = NULL;
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_releaseBuffers(JNIEnv *env, jobject self) {
    if (nativeIdOf(env, self) == toolkitGeneration) releaseEverything(env);
    setNativeId(env, self, 0);
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_dispose(JNIEnv *env, jobject self, jboolean unused) {
    (void) unused;
    Java_sw3d_Toolkit_releaseBuffers(env, self);
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setAmbientIntensity(JNIEnv *env, jobject self, jfloat globalAmbient) {
    (void) env;
    (void) self;

    ambient = globalAmbient;
}

/**
 * Fills the whole back buffer. The client passes a colour with no alpha in it, and the surface
 * ignores the top byte, so it is written straight through.
 */
/**
 * Says once for each colour the client clears the picture to, when it is started with SW3D_WATER
 * set.
 *
 * The client only clears the picture when it has no sky to draw behind the world. What it leaves
 * under the horizon is what water with no bed under it is drawn through, so which of the two the
 * client is doing decides what that water is drawn over.
 */
static void clearedTo(uint32_t colour) {
#ifdef SW3D_WASM
    (void) colour;
    return;
#else
    static int listening = -1;
    if (listening == -1) {
        listening = switchedOff("SW3D_WATER");
    }

    enum { KINDS = 8 };
    static uint32_t seen[KINDS];
    static int count;

    if (!listening) {
        return;
    }

    for (int at = 0; at < count; at++) {
        if (seen[at] == colour) {
            return;
        }
    }

    if (count < KINDS) {
        seen[count++] = colour;
    }

    fprintf(stderr, "sw3d water: the client cleared the picture to %08x\n", colour);
#endif
}

/**
 * Clears the picture to one colour.
 *
 * The clear is a rectangle over the whole picture laid down solid, and is cut to what may be
 * drawn on like any other. The client narrows that to the part of the window the world is drawn
 * in before it clears, so a clear that paid no attention to it painted over everything else the
 * client had already put on the window.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_clear(JNIEnv *env, jobject self, jint colour) {
    (void) env;
    (void) self;

    clearedTo((uint32_t) colour);

    if (raster.pixels == NULL) {
        return;
    }

    fillRect(0, 0, raster.width, raster.height, (uint32_t) colour, BLEND_OPAQUE);
}

/** 742 Java_ja_ba clears colour (bit 0) and depth (bit 1) independently. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_clearBuffers(JNIEnv *env, jobject self, jint flags, jint colour) {
    if (flags & 1) Java_sw3d_Toolkit_clear(env, self, colour);
    if (flags & 2) Java_sw3d_Toolkit_clearDepth(env, self);
}

static PointLight lights[POINT_LIGHTS];
static int litCount;

int pointLightCount(void) {
    return litCount;
}

const PointLight *pointLight(int which) {
    return &lights[which];
}

/**
 * Gives the toolkit the lights that have a place in the world.
 *
 * Five whole numbers describe each light: where it is, how far it reaches, and what colour it
 * is. The strengths come separately as floats, one per light, and a strength above one is taken
 * as one.
 *
 * Only the first four are kept. A count above four is cut to four, and the strength array is
 * read for as many lights as are kept.
 *
 * The client passes its shared scratch arrays (24573 ints), so only the kept lights' numbers are
 * copied out of them: JNI here copies a whole array for GetIntArrayElements, and this runs for
 * every entity drawn. An array too short for the kept lights keeps as many as it describes.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setLights(JNIEnv *env, jobject self, jint count, jintArray described,
        jfloatArray strengths) {
    (void) self;

    int kept = count < POINT_LIGHTS ? count : POINT_LIGHTS;
    litCount = kept;

    if (kept <= 0 || described == NULL || strengths == NULL) {
        return;
    }

    int describedLights = (int) (*env)->GetArrayLength(env, described) / 5;
    int strengthLights = (int) (*env)->GetArrayLength(env, strengths);
    if (kept > describedLights) {
        kept = describedLights;
    }
    if (kept > strengthLights) {
        kept = strengthLights;
    }
    litCount = kept;
    if (kept <= 0) {
        return;
    }

    jint places[POINT_LIGHTS * 5];
    jfloat strong[POINT_LIGHTS];
    (*env)->GetIntArrayRegion(env, described, 0, kept * 5, places);
    (*env)->GetFloatArrayRegion(env, strengths, 0, kept, strong);

    {
        for (int light = 0; light < kept; light++) {
            const jint *described5 = &places[(size_t) light * 5];
            PointLight *into = &lights[light];

            into->place[0] = (float) described5[0];
            into->place[1] = (float) described5[1];
            into->place[2] = (float) described5[2];
            into->place[3] = 0.0f;

            /* One is the most a strength counts for, and a strength that is not a number is kept. */
            float held = 1.0f < strong[light] ? 1.0f : strong[light];
            uint32_t range = (uint32_t) described5[3];

            into->reach = (float) (int32_t) (range * range) * held * 256.0f;
            into->colour = (uint32_t) described5[4];
        }
    }
}

/*
 * Era A (revisions 583..627) sw3d JNI compatibility adapters.
 *
 * Revisions 583..627 use an earlier JNI shape where Matrix, Sprite, Model.animate, and Worker read
 * their own native handle from `this.nativeid` (`nativeIdOf(env, self)`) and pass peer objects
 * (`Model`, `Matrix`, `Ground`, `Mask`, `Sprite`) as `jobject`s rather than `jlong` handles.
 * Revisions 583..604 also use zero-arg `dispose()V` instead of `dispose(Z)V`, and 583..617 use
 * a 13/14-argument `describeTexture`/`uploadTexture` plus combined model+particle Worker draws.
 *
 * Every adapter here forwards directly to the canonical implementations in the rest of `sw3d`.
 */

#include <stddef.h>
#include <stdint.h>

#include "sw3d.h"

/* Canonical exports defined in the other sw3d translation units. */
extern void JNICALL Java_sw3d_Toolkit_dispose(JNIEnv *env, jobject self, jboolean unused);
extern void JNICALL Java_sw3d_Toolkit_setCamera(JNIEnv *env, jobject self, jlong matrix);
extern void JNICALL Java_sw3d_Toolkit_clearDepth(JNIEnv *env, jobject self);
extern void JNICALL Java_sw3d_Toolkit_describeTexture(
    JNIEnv *env, jobject self, jshort texture, jshort averageColour, jint alphaBlendMode,
    jbyte effectType, jbyte effectParam1, jint effectParam2, jboolean small, jbyte alpha,
    jbyte brightness, jbyte speedU, jbyte speedV, jboolean disableable, jboolean skipFaces,
    jboolean unusedFlag, jboolean repeatsU, jboolean repeatsV, jbyte mipmap, jboolean hdr,
    jboolean transposed, jint colourOp);
extern void JNICALL Java_sw3d_Toolkit_uploadTexture(
    JNIEnv *env, jobject self, jshort texture, jintArray given, jshort averageColour,
    jint alphaBlendMode, jbyte effectType, jbyte effectParam1, jint effectParam2, jboolean small,
    jbyte alpha, jbyte brightness, jbyte speedU, jbyte speedV, jboolean disableable,
    jboolean skipFaces, jboolean unusedFlag, jboolean repeatsU, jboolean repeatsV, jbyte mipmap,
    jboolean hdr, jboolean transposed, jint colourOp);
extern jint JNICALL Java_sw3d_Toolkit_clipSegment(
    JNIEnv *env, jobject self, jint x1, jint y1, jint z1, jint x2, jint y2, jint z2);

extern void JNICALL Java_sw3d_Surface_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Pool_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Mask_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Shadow_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_MonoFont_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_PalettedFont_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Ground_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Model_dispose(JNIEnv *env, jobject self, jboolean immediate);
extern void JNICALL Java_sw3d_Model_animate(
    JNIEnv *env, jobject self, jlong handle, jint step, jintArray named,
    jint x, jint y, jint z, jint order, jboolean alsoNormals);

extern void JNICALL Java_sw3d_Matrix_dispose(JNIEnv *env, jobject self, jlong handle, jboolean immediate);
extern void JNICALL Java_sw3d_Matrix_setIdentity(JNIEnv *env, jobject self, jlong handle);
extern void JNICALL Java_sw3d_Matrix_setTranslation(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z);
extern void JNICALL Java_sw3d_Matrix_translate(JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z);
extern void JNICALL Java_sw3d_Matrix_setRotationX(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_setRotationY(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_setRotationZ(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_rotateX(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_rotateY(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_rotateZ(JNIEnv *env, jobject self, jlong handle, jint angle);
extern void JNICALL Java_sw3d_Matrix_setCamera(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z, jint aboutX, jint aboutY, jint aboutZ);
extern void JNICALL Java_sw3d_Matrix_copyFrom(JNIEnv *env, jobject self, jlong handle, jlong other);
extern void JNICALL Java_sw3d_Matrix_transformPoint(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z, jintArray destination);
extern void JNICALL Java_sw3d_Matrix_untransformInPlace(
    JNIEnv *env, jobject self, jlong handle, jintArray destination);
extern void JNICALL Java_sw3d_Matrix_untransformPoint(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z, jintArray destination);
extern void JNICALL Java_sw3d_Matrix_rotateInPlace(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint z, jintArray destination);

extern void JNICALL Java_sw3d_Sprite_createFromPixels(
    JNIEnv *env, jobject self, jobject toolkit, jintArray source, jint offset, jint stride,
    jint width, jint height, jboolean opaque);
extern void JNICALL Java_sw3d_Sprite_createFromDrawn(
    JNIEnv *env, jobject self, jobject toolkit, jint x, jint y, jint width, jint height, jboolean solid);
extern void JNICALL Java_sw3d_Sprite_createBlank(JNIEnv *env, jobject self, jobject toolkit, jint width, jint height);
extern void JNICALL Java_sw3d_Sprite_createFromPalette(
    JNIEnv *env, jobject self, jobject toolkit, jintArray palette, jbyteArray ink, jbyteArray alpha,
    jint offset, jint stride, jint width, jint height);
extern void JNICALL Java_sw3d_Sprite_dispose(JNIEnv *env, jobject self, jlong handle, jboolean immediate);
extern jint JNICALL Java_sw3d_Sprite_getWidth(JNIEnv *env, jobject self, jlong handle);
extern jint JNICALL Java_sw3d_Sprite_getHeight(JNIEnv *env, jobject self, jlong handle);
extern jint JNICALL Java_sw3d_Sprite_getFullWidth(JNIEnv *env, jobject self, jlong handle);
extern jint JNICALL Java_sw3d_Sprite_getFullHeight(JNIEnv *env, jobject self, jlong handle);
extern void JNICALL Java_sw3d_Sprite_setPadding(
    JNIEnv *env, jobject self, jlong handle, jint left, jint top, jint right, jint bottom);
extern void JNICALL Java_sw3d_Sprite_takeAlphaFromDrawn(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint part);
extern void JNICALL Java_sw3d_Sprite_copyFromDrawn(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint width, jint height, jint fromX, jint fromY);
extern void JNICALL Java_sw3d_Sprite_draw(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint op, jint colour, jint mode);
extern void JNICALL Java_sw3d_Sprite_drawMasked(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jlong mask, jint across, jint down);
extern void JNICALL Java_sw3d_Sprite_drawScaled(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint width, jint height,
    jint op, jint colour, jint mode, jint smooth);
extern void JNICALL Java_sw3d_Sprite_drawTiled(
    JNIEnv *env, jobject self, jlong handle, jint x, jint y, jint width, jint height,
    jint op, jint colour, jint mode);
extern void JNICALL Java_sw3d_Sprite_drawRotated(
    JNIEnv *env, jobject self, jlong handle, jfloat x0, jfloat y0, jfloat x1, jfloat y1,
    jfloat x2, jfloat y2, jint op, jint colour, jint mode, jint unused);
extern void JNICALL Java_sw3d_Sprite_drawRotatedMasked(
    JNIEnv *env, jobject self, jlong handle, jfloat x0, jfloat y0, jfloat x1, jfloat y1,
    jfloat x2, jfloat y2, jint op, jlong mask, jint across, jint down);

extern void JNICALL Java_sw3d_Worker_create(
    JNIEnv *env, jobject self, jlong held, jobject toolkit, jint width, jint height);
extern void JNICALL Java_sw3d_Worker_claim(JNIEnv *env, jobject self, jlong held);
extern void JNICALL Java_sw3d_Worker_release(JNIEnv *env, jobject self, jlong held);
extern void JNICALL Java_sw3d_Worker_dispose(JNIEnv *env, jobject self, jlong held, jboolean immediate);
extern void JNICALL Java_sw3d_Worker_drawTile(
    JNIEnv *env, jobject self, jlong worker, jlong ground, jint x, jint z);
extern void JNICALL Java_sw3d_Worker_drawMap(
    JNIEnv *env, jobject self, jlong worker, jlong ground, jint originAcross, jint originDown,
    jint size, jint fromX, jint fromZ, jint toX, jint toZ, jobjectArray visible);
extern void JNICALL Java_sw3d_Worker_drawModel(
    JNIEnv *env, jobject self, jlong worker, jlong model, jlong matrix, jintArray cylinder, jint flags);
extern void JNICALL Java_sw3d_Worker_drawModelOrtho(
    JNIEnv *env, jobject self, jlong worker, jlong model, jlong matrix, jintArray cylinder, jint smaller, jint unused);
extern jboolean JNICALL Java_sw3d_Worker_pickModel(
    JNIEnv *env, jobject self, jlong worker, jlong model, jint x, jint y, jlong matrix, jboolean quick);
extern void JNICALL Java_sw3d_Worker_mergeNormals(
    JNIEnv *env, jobject self, jlong worker, jlong first, jlong second, jint x, jint y, jint z, jboolean marked);
extern void JNICALL Java_sw3d_Worker_drawWideLine(
    JNIEnv *env, jobject self, jlong worker, jobject surface,
    jint x1, jint y1, jint x2, jint y2, jint colour, jint width, jint mode);
extern void JNICALL Java_sw3d_Worker_drawParticles(
    JNIEnv *env, jobject self, jlong worker, jobject toolkit,
    jintArray places, jintArray colours, jintArray sizes, jshortArray textures, jint count);
extern void JNICALL Java_sw3d_Worker_transformParticleVertices(
    JNIEnv *env, jobject self, jlong worker, jlong model, jintArray into, jlong matrix);

/* ── Zero-arg dispose()V adapters for revisions 583..604 ─────────────────────────────────────── */

JNIEXPORT void JNICALL Java_sw3d_Toolkit_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Toolkit_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Surface_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Surface_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Pool_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Pool_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Mask_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Mask_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Shadow_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Shadow_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_MonoFont_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_MonoFont_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_PalettedFont_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_PalettedFont_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Ground_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Ground_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Model_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Model_dispose(env, self, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Matrix_dispose(env, self, nativeIdOf(env, self), JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Sprite_dispose(env, self, nativeIdOf(env, self), JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_dispose0(JNIEnv *env, jobject self) {
    Java_sw3d_Worker_dispose(env, self, nativeIdOf(env, self), JNI_FALSE);
}

/* ── Toolkit Era A adapters ──────────────────────────────────────────────────────────────────── */

static float depthBiasRange = 3000.0f;
static float depthBiasOffset = 0.0f;

float depthOffset583(void) {
    return depthBiasOffset;
}

/* The client sets different projection offsets for terrain and scenery. Keep scenery
 * in the ordinary depth buffer and apply the relative transform to the ground only.
 * For a bias b the GL client scales the reciprocal depth term by (r/(r+b))^2 and
 * adds b/(r+b)^2 times that term's original coefficient to the constant term. */
void biasGround583(float groundOffset, float *constant, float *reciprocal) {
    if (groundOffset <= 0.0f || groundOffset <= depthBiasOffset || depthBiasRange <= 0.0f) {
        return;
    }
    float terrain = depthBiasRange + groundOffset;
    float scenery = depthBiasRange + depthBiasOffset;
    float ratio = scenery / terrain;
    float scale = ratio * ratio;
    *constant += *reciprocal * (groundOffset * scale - depthBiasOffset) / (depthBiasRange * depthBiasRange);
    *reciprocal *= scale;
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setCamera583(JNIEnv *env, jobject self, jobject matrix) {
    Java_sw3d_Toolkit_setCamera(env, self, nativeIdOf(env, matrix));
}

/*
 * Revisions 583..617 never clear the distances: their toolkit's method for it is an empty Java one,
 * as it is in the client's own software renderer, which paints from the back forwards (618 makes
 * it a native, `Toolkit.clearDepth`). This renderer keeps distances, so left alone a frame stays
 * hidden behind the ones before it. Whatever the client draws under a camera it has just set (the
 * world, a model in an interface) starts with them cleared instead. Only when something is drawn:
 * it also sets a camera twice for every name over a head, to find where that goes.
 */
static int distancesStale;

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setPaintingCamera583(JNIEnv *env, jobject self, jobject matrix) {
    Java_sw3d_Toolkit_setCamera583(env, self, matrix);
    distancesStale = 1;
}

/* Before anything that is drawn under the camera. */
static void startPainting(JNIEnv *env, jobject self) {
    if (distancesStale) {
        distancesStale = 0;
        Java_sw3d_Toolkit_clearDepth(env, self);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setRenderTargetSprite583(JNIEnv *env, jobject self, jobject sprite) {
    (void) self;
    void *surface = (void *) (intptr_t) nativeIdOf(env, sprite);
    if (surface == NULL) {
        rasterUse(NULL, 0, 0);
        return;
    }
    int w = spriteWidthOf(surface);
    int h = spriteHeightOf(surface);
    rasterUse(spritePixelsOf(surface), w, h);
    projectionMiddled(w, h);
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_setDepthOffset583(JNIEnv *env, jobject self, jfloat range, jfloat offset) {
    (void) env;
    (void) self;
    depthBiasRange = range;
    depthBiasOffset = offset;
}

JNIEXPORT jfloat JNICALL Java_sw3d_Toolkit_getDepthBiasRange583(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;
    return depthBiasRange;
}

JNIEXPORT jfloat JNICALL Java_sw3d_Toolkit_getDepthBiasOffset583(JNIEnv *env, jobject self) {
    (void) env;
    (void) self;
    return depthBiasOffset;
}

JNIEXPORT jboolean JNICALL Java_sw3d_Toolkit_isSegmentVisible583(
    JNIEnv *env, jobject self, jint x1, jint y1, jint z1, jint x2, jint y2, jint z2) {
    return Java_sw3d_Toolkit_clipSegment(env, self, x1, y1, z1, x2, y2, z2) == 0 ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_describeTexture583(
    JNIEnv *env, jobject self, jshort texture, jbyte alpha, jbyte brightness,
    jboolean small, jboolean disableable, jboolean skipFaces,
    jbyte speedU, jbyte speedV, jbyte effectType, jint averageColour,
    jint colourOp, jboolean repeatsU, jboolean repeatsV) {
    Java_sw3d_Toolkit_describeTexture(
        env, self, texture, (jshort) averageColour, 0, effectType, 0, 0,
        small, alpha, brightness, speedU, speedV, disableable, skipFaces,
        JNI_FALSE, repeatsU, repeatsV, 0, JNI_FALSE, JNI_FALSE, colourOp);
}

JNIEXPORT void JNICALL Java_sw3d_Toolkit_uploadTexture583(
    JNIEnv *env, jobject self, jshort texture, jbyte alpha, jbyte brightness,
    jboolean small, jboolean disableable, jboolean skipFaces,
    jbyte speedU, jbyte speedV, jbyte effectType, jint averageColour,
    jint colourOp, jboolean repeatsU, jboolean repeatsV, jintArray pixels) {
    Java_sw3d_Toolkit_uploadTexture(
        env, self, texture, pixels, (jshort) averageColour, 0, effectType, 0, 0,
        small, alpha, brightness, speedU, speedV, disableable, skipFaces,
        JNI_FALSE, repeatsU, repeatsV, 0, JNI_FALSE, JNI_FALSE, colourOp);
}

/* ── Model Era A adapter ─────────────────────────────────────────────────────────────────────── */

JNIEXPORT void JNICALL Java_sw3d_Model_animate583(
    JNIEnv *env, jobject self, jint step, jintArray named,
    jint x, jint y, jint z, jint order, jboolean alsoNormals) {
    Java_sw3d_Model_animate(env, self, nativeIdOf(env, self), step, named, x, y, z, order, alsoNormals);
}

/* ── Matrix Era A adapters ───────────────────────────────────────────────────────────────────── */

JNIEXPORT void JNICALL Java_sw3d_Matrix_dispose583(JNIEnv *env, jobject self, jboolean immediate) {
    Java_sw3d_Matrix_dispose(env, self, nativeIdOf(env, self), immediate);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setIdentity583(JNIEnv *env, jobject self) {
    Java_sw3d_Matrix_setIdentity(env, self, nativeIdOf(env, self));
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setTranslation583(JNIEnv *env, jobject self, jint x, jint y, jint z) {
    Java_sw3d_Matrix_setTranslation(env, self, nativeIdOf(env, self), x, y, z);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_translate583(JNIEnv *env, jobject self, jint x, jint y, jint z) {
    Java_sw3d_Matrix_translate(env, self, nativeIdOf(env, self), x, y, z);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationX583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_setRotationX(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationY583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_setRotationY(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setRotationZ583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_setRotationZ(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateX583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_rotateX(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateY583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_rotateY(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateZ583(JNIEnv *env, jobject self, jint angle) {
    Java_sw3d_Matrix_rotateZ(env, self, nativeIdOf(env, self), angle);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_setCamera583(
    JNIEnv *env, jobject self, jint x, jint y, jint z, jint aboutX, jint aboutY, jint aboutZ) {
    Java_sw3d_Matrix_setCamera(env, self, nativeIdOf(env, self), x, y, z, aboutX, aboutY, aboutZ);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_copyFrom583(JNIEnv *env, jobject self, jobject other) {
    Java_sw3d_Matrix_copyFrom(env, self, nativeIdOf(env, self), nativeIdOf(env, other));
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_transformPoint583(
    JNIEnv *env, jobject self, jint x, jint y, jint z, jintArray destination) {
    Java_sw3d_Matrix_transformPoint(env, self, nativeIdOf(env, self), x, y, z, destination);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_untransformInPlace583(
    JNIEnv *env, jobject self, jintArray destination) {
    Java_sw3d_Matrix_untransformInPlace(env, self, nativeIdOf(env, self), destination);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_untransformPoint583(
    JNIEnv *env, jobject self, jint x, jint y, jint z, jintArray destination) {
    Java_sw3d_Matrix_untransformPoint(env, self, nativeIdOf(env, self), x, y, z, destination);
}
JNIEXPORT void JNICALL Java_sw3d_Matrix_rotateInPlace583(
    JNIEnv *env, jobject self, jint x, jint y, jint z, jintArray destination) {
    Java_sw3d_Matrix_rotateInPlace(env, self, nativeIdOf(env, self), x, y, z, destination);
}

/* ── Sprite Era A adapters ───────────────────────────────────────────────────────────────────── */

JNIEXPORT void JNICALL Java_sw3d_Sprite_createAlphaFromPixels583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool,
    jintArray source, jint offset, jint stride, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createFromPixels(env, self, toolkit, source, offset, stride, width, height, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_createOpaqueFromPixels583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool,
    jintArray source, jint offset, jint stride, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createFromPixels(env, self, toolkit, source, offset, stride, width, height, JNI_TRUE);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_createAlphaFromDrawn583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool, jint x, jint y, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createFromDrawn(env, self, toolkit, x, y, width, height, JNI_FALSE);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_createOpaqueFromDrawn583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool, jint x, jint y, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createFromDrawn(env, self, toolkit, x, y, width, height, JNI_TRUE);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_createBlank583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createBlank(env, self, toolkit, width, height);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_createFromPalette583(
    JNIEnv *env, jobject self, jobject toolkit, jobject pool,
    jintArray palette, jbyteArray ink, jint offset, jint stride, jint width, jint height) {
    (void) pool;
    Java_sw3d_Sprite_createFromPalette(env, self, toolkit, palette, ink, NULL, offset, stride, width, height);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_dispose583(JNIEnv *env, jobject self, jboolean immediate) {
    Java_sw3d_Sprite_dispose(env, self, nativeIdOf(env, self), immediate);
}
JNIEXPORT jint JNICALL Java_sw3d_Sprite_getWidth583(JNIEnv *env, jobject self) {
    return Java_sw3d_Sprite_getWidth(env, self, nativeIdOf(env, self));
}
JNIEXPORT jint JNICALL Java_sw3d_Sprite_getHeight583(JNIEnv *env, jobject self) {
    return Java_sw3d_Sprite_getHeight(env, self, nativeIdOf(env, self));
}
JNIEXPORT jint JNICALL Java_sw3d_Sprite_getFullWidth583(JNIEnv *env, jobject self) {
    return Java_sw3d_Sprite_getFullWidth(env, self, nativeIdOf(env, self));
}
JNIEXPORT jint JNICALL Java_sw3d_Sprite_getFullHeight583(JNIEnv *env, jobject self) {
    return Java_sw3d_Sprite_getFullHeight(env, self, nativeIdOf(env, self));
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_setPadding583(
    JNIEnv *env, jobject self, jint left, jint top, jint right, jint bottom) {
    Java_sw3d_Sprite_setPadding(env, self, nativeIdOf(env, self), left, top, right, bottom);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_takeAlphaFromDrawn583(
    JNIEnv *env, jobject self, jint x, jint y, jint part) {
    Java_sw3d_Sprite_takeAlphaFromDrawn(env, self, nativeIdOf(env, self), x, y, part);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_copyFromDrawn583(
    JNIEnv *env, jobject self, jint x, jint y, jint width, jint height, jint fromX, jint fromY) {
    Java_sw3d_Sprite_copyFromDrawn(env, self, nativeIdOf(env, self), x, y, width, height, fromX, fromY);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_draw583(
    JNIEnv *env, jobject self, jint x, jint y, jint op, jint colour, jint mode) {
    Java_sw3d_Sprite_draw(env, self, nativeIdOf(env, self), x, y, op, colour, mode);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawMasked583(
    JNIEnv *env, jobject self, jint x, jint y, jobject mask, jint across, jint down) {
    Java_sw3d_Sprite_drawMasked(env, self, nativeIdOf(env, self), x, y, nativeIdOf(env, mask), across, down);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawScaled583(
    JNIEnv *env, jobject self, jint x, jint y, jint width, jint height, jint op, jint colour, jint mode) {
    Java_sw3d_Sprite_drawScaled(env, self, nativeIdOf(env, self), x, y, width, height, op, colour, mode, 0);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawScaled618(
    JNIEnv *env, jobject self, jint x, jint y, jint width, jint height, jint op, jint colour, jint mode, jint smooth) {
    Java_sw3d_Sprite_drawScaled(env, self, nativeIdOf(env, self), x, y, width, height, op, colour, mode, smooth);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawTiled583(
    JNIEnv *env, jobject self, jint x, jint y, jint width, jint height, jint op, jint colour, jint mode) {
    Java_sw3d_Sprite_drawTiled(env, self, nativeIdOf(env, self), x, y, width, height, op, colour, mode);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawRotated583(
    JNIEnv *env, jobject self, jfloat x0, jfloat y0, jfloat x1, jfloat y1, jfloat x2, jfloat y2,
    jint op, jint colour, jint mode) {
    Java_sw3d_Sprite_drawRotated(env, self, nativeIdOf(env, self), x0, y0, x1, y1, x2, y2, op, colour, mode, 0);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawRotated618(
    JNIEnv *env, jobject self, jfloat x0, jfloat y0, jfloat x1, jfloat y1, jfloat x2, jfloat y2,
    jint op, jint colour, jint mode, jint unused) {
    Java_sw3d_Sprite_drawRotated(env, self, nativeIdOf(env, self), x0, y0, x1, y1, x2, y2, op, colour, mode, unused);
}
JNIEXPORT void JNICALL Java_sw3d_Sprite_drawRotatedMasked583(
    JNIEnv *env, jobject self, jfloat x0, jfloat y0, jfloat x1, jfloat y1, jfloat x2, jfloat y2,
    jobject mask, jint across, jint down) {
    Java_sw3d_Sprite_drawRotatedMasked(
        env, self, nativeIdOf(env, self), x0, y0, x1, y1, x2, y2, 1, nativeIdOf(env, mask), across, down);
}

/* ── Worker Era A adapters ───────────────────────────────────────────────────────────────────── */

JNIEXPORT void JNICALL Java_sw3d_Worker_create583(
    JNIEnv *env, jobject self, jobject toolkit, jint width, jint height) {
    Java_sw3d_Worker_create(env, self, 0, toolkit, width, height);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_claim583(JNIEnv *env, jobject self) {
    Java_sw3d_Worker_claim(env, self, nativeIdOf(env, self));
}
JNIEXPORT void JNICALL Java_sw3d_Worker_release583(JNIEnv *env, jobject self) {
    Java_sw3d_Worker_release(env, self, nativeIdOf(env, self));
}
JNIEXPORT void JNICALL Java_sw3d_Worker_dispose583(JNIEnv *env, jobject self, jboolean immediate) {
    Java_sw3d_Worker_dispose(env, self, nativeIdOf(env, self), immediate);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawTile583(
    JNIEnv *env, jobject self, jobject ground, jint x, jint z) {
    startPainting(env, self);
    Java_sw3d_Worker_drawTile(env, self, nativeIdOf(env, self), nativeIdOf(env, ground), x, z);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawMap583(
    JNIEnv *env, jobject self, jobject ground, jint originAcross, jint originDown,
    jint size, jint fromX, jint fromZ, jint toX, jint toZ, jobjectArray visible) {
    startPainting(env, self);
    Java_sw3d_Worker_drawMap(
        env, self, nativeIdOf(env, self), nativeIdOf(env, ground),
        originAcross, originDown, size, fromX, fromZ, toX, toZ, visible);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawModel583(
    JNIEnv *env, jobject self, jobject model, jobject matrix, jintArray cylinder, jint flags) {
    startPainting(env, self);
    Java_sw3d_Worker_drawModel(
        env, self, nativeIdOf(env, self), nativeIdOf(env, model), nativeIdOf(env, matrix), cylinder, flags);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawModelOrtho583(
    JNIEnv *env, jobject self, jobject model, jobject matrix, jintArray cylinder, jint smaller, jint unused) {
    startPainting(env, self);
    Java_sw3d_Worker_drawModelOrtho(
        env, self, nativeIdOf(env, self), nativeIdOf(env, model), nativeIdOf(env, matrix), cylinder, smaller, unused);
}
JNIEXPORT jboolean JNICALL Java_sw3d_Worker_pickModel583(
    JNIEnv *env, jobject self, jobject model, jint x, jint y, jobject matrix, jboolean quick) {
    return Java_sw3d_Worker_pickModel(
        env, self, nativeIdOf(env, self), nativeIdOf(env, model), x, y, nativeIdOf(env, matrix), quick);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_mergeNormals583(
    JNIEnv *env, jobject self, jobject first, jobject second, jint x, jint y, jint z, jboolean marked) {
    Java_sw3d_Worker_mergeNormals(
        env, self, nativeIdOf(env, self), nativeIdOf(env, first), nativeIdOf(env, second), x, y, z, marked);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawWideLine583(
    JNIEnv *env, jobject self, jobject surface,
    jint x1, jint y1, jint x2, jint y2, jint colour, jint width, jint mode) {
    startPainting(env, self);
    Java_sw3d_Worker_drawWideLine(
        env, self, nativeIdOf(env, self), surface, x1, y1, x2, y2, colour, width, mode);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_drawParticles583(
    JNIEnv *env, jobject self, jobject toolkit,
    jintArray places, jintArray colours, jintArray sizes, jshortArray textures, jint count) {
    startPainting(env, self);
    Java_sw3d_Worker_drawParticles(
        env, self, nativeIdOf(env, self), toolkit, places, colours, sizes, textures, count);
}
JNIEXPORT void JNICALL Java_sw3d_Worker_transformParticleVertices583(
    JNIEnv *env, jobject self, jobject model, jintArray into, jobject matrix) {
    Java_sw3d_Worker_transformParticleVertices(
        env, self, nativeIdOf(env, self), nativeIdOf(env, model), into, nativeIdOf(env, matrix));
}

JNIEXPORT void JNICALL Java_sw3d_Worker_drawModels583(
    JNIEnv *env, jobject self, jobject toolkit, jobjectArray models, jobject matrix,
    jintArray cylinder, jint unused, jint flags) {
    (void) toolkit;
    (void) unused;
    if (models == NULL) {
        return;
    }
    startPainting(env, self);
    jlong workerId = nativeIdOf(env, self);
    jlong matrixId = nativeIdOf(env, matrix);
    jsize count = (*env)->GetArrayLength(env, models);
    for (jsize i = 0; i < count; i++) {
        jobject model = (*env)->GetObjectArrayElement(env, models, i);
        if (model != NULL) {
            Java_sw3d_Worker_drawModel(env, self, workerId, nativeIdOf(env, model), matrixId, cylinder, flags);
            (*env)->DeleteLocalRef(env, model);
        }
    }
}

JNIEXPORT void JNICALL Java_sw3d_Worker_drawModelWithParticles583(
    JNIEnv *env, jobject self, jobject toolkit, jobject model, jobject matrix,
    jintArray cylinder, jint flags, jintArray places, jintArray colours, jintArray sizes,
    jshortArray textures, jbyteArray extraBytes, jint particleCount, jintArray extraInts) {
    (void) extraBytes;
    (void) extraInts;
    startPainting(env, self);
    jlong workerId = nativeIdOf(env, self);
    if (model != NULL) {
        Java_sw3d_Worker_drawModel(
            env, self, workerId, nativeIdOf(env, model), nativeIdOf(env, matrix), cylinder, flags);
    }
    if (particleCount > 0) {
        Java_sw3d_Worker_drawParticles(
            env, self, workerId, toolkit, places, colours, sizes, textures, particleCount);
    }
}

JNIEXPORT void JNICALL Java_sw3d_Worker_drawModelsWithParticles583(
    JNIEnv *env, jobject self, jobject toolkit, jobjectArray models, jobject matrix,
    jintArray cylinder, jint flags, jintArray places, jintArray colours, jintArray sizes,
    jshortArray textures, jbyteArray extraBytes, jint particleCount, jintArray extraInts) {
    (void) extraBytes;
    (void) extraInts;
    startPainting(env, self);
    jlong workerId = nativeIdOf(env, self);
    if (models != NULL) {
        jlong matrixId = nativeIdOf(env, matrix);
        jsize count = (*env)->GetArrayLength(env, models);
        for (jsize i = 0; i < count; i++) {
            jobject model = (*env)->GetObjectArrayElement(env, models, i);
            if (model != NULL) {
                Java_sw3d_Worker_drawModel(
                    env, self, workerId, nativeIdOf(env, model), matrixId, cylinder, flags);
                (*env)->DeleteLocalRef(env, model);
            }
        }
    }
    if (particleCount > 0) {
        Java_sw3d_Worker_drawParticles(
            env, self, workerId, toolkit, places, colours, sizes, textures, particleCount);
    }
}

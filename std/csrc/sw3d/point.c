/*
 * Where a point in the world lands on the buffer, and what is already on it.
 *
 * The client asks these for the drawing it does itself rather than through a model: where to put
 * the marker over a player's head, whether a thing is on the screen at all, what the picture looks
 * like so far. Everything here answers in the corner of the buffer that may be drawn on, which is
 * where the client draws.
 */

#include <stdlib.h>

#include "sw3d.h"

/** A point's place on the buffer, and how far from the eye it was. */
typedef struct {
    int across;
    int down;
    int away;
} Landing;

/** What a point that is not on the screen answers. */
static const Landing NOWHERE = { -1, -1, -1 };

/**
 * One of the three numbers a point becomes once the camera has had it.
 *
 * The camera's matrix is read a column at a time because the client asks for one point at a time,
 * and the distance is wanted before either of the other two: a point too near or too far is
 * answered without the rest being worked out at all.
 */
static float throughCamera(const float *camera, float x, float y, float z, int column) {
    return x * camera[column] + y * camera[4 + column] + z * camera[8 + column]
        + camera[12 + column];
}

/**
 * Where a point lands, given what it is divided by.
 *
 * Dividing by the distance is what puts a point where the eye sees it. Dividing by a fixed number
 * instead lays it flat, which is how the client places a thing that should not shrink as it goes
 * away.
 */
static inline int32_t sseToInt32(float value) {
    if (!(value >= -2147483648.0f && value < 2147483648.0f)) {
        return (int32_t) 0x80000000u;
    }
    return (int32_t) value;
}

static Landing landing(float x, float y, float z, float divisor, int bounded) {
    const void *held = cameraMatrix();
    if (held == NULL) {
        return NOWHERE;
    }

    const float *camera = matrixRows(held);
    const Projection *view = projection();
    float away = throughCamera(camera, x, y, z, 2);

    if (bounded && !(away >= view->near && away <= view->far)) {
        return NOWHERE;
    }

    float across = throughCamera(camera, x, y, z, 0) * view->scaleX / divisor;
    float fromLeft = (float) raster.clipLeft - view->centreX;
    float fromRight = (float) raster.clipRight - view->centreX;

    if (bounded && !(across >= fromLeft && across <= fromRight)) {
        return NOWHERE;
    }

    float down = throughCamera(camera, x, y, z, 1) * view->scaleY / divisor;
    float fromTop = (float) raster.clipTop - view->centreY;
    float fromBottom = (float) raster.clipBottom - view->centreY;

    if (bounded && !(down >= fromTop && down <= fromBottom)) {
        return NOWHERE;
    }

    Landing where;
    where.across = sseToInt32(across - fromLeft);
    where.down = sseToInt32(down - fromTop);
    where.away = sseToInt32(away);
    return where;
}

static void answer(JNIEnv *env, jintArray destination, Landing where) {
    if (destination == NULL) {
        return;
    }

    jint written[3] = { where.across, where.down, where.away };
    (*env)->SetIntArrayRegion(env, destination, 0, 3, written);
}

/**
 * Where a point lands, or nowhere when it is off the screen or outside the two planes.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_projectClipped(JNIEnv *env, jobject self, jint x, jint y, jint z,
                                   jintArray destination) {
    (void) self;

    float away = 0.0f;
    const void *held = cameraMatrix();
    if (held != NULL) {
        away = throughCamera(matrixRows(held), (float) x, (float) y, (float) z, 2);
    }

    answer(env, destination, landing((float) x, (float) y, (float) z, away, 1));
}

/**
 * Where a point lands, answered even when it is nowhere near the screen.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_projectPoint(JNIEnv *env, jobject self, jint x, jint y, jint z,
                                  jintArray destination) {
    (void) self;

    float away = 0.0f;
    const void *held = cameraMatrix();
    if (held != NULL) {
        away = throughCamera(matrixRows(held), (float) x, (float) y, (float) z, 2);
    }

    answer(env, destination, landing((float) x, (float) y, (float) z, away, 0));
}

/**
 * Where a point lands when it is laid flat rather than seen in perspective.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_projectClippedOrtho(JNIEnv *env, jobject self, jint x, jint y, jint z,
                                   jint spread, jintArray destination) {
    (void) self;

    answer(env, destination, landing((float) x, (float) y, (float) z, (float) spread, 1));
}

/**
 * What may be drawn on, as left, top, right and bottom.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_getClipping(JNIEnv *env, jobject self, jintArray destination) {
    (void) self;

    if (destination == NULL) {
        return;
    }

    jint written[4] = {
        raster.clipLeft,
        raster.clipTop,
        raster.clipRight,
        raster.clipBottom
    };

    (*env)->SetIntArrayRegion(env, destination, 0, 4, written);
}

/**
 * Where the middle of the picture is and how wide a field runs through it.
 */
JNIEXPORT jintArray JNICALL Java_sw3d_Toolkit_getProjection(JNIEnv *env, jobject self) {
    (void) self;

    jintArray answered = (*env)->NewIntArray(env, 4);
    if (answered == NULL) {
        return NULL;
    }

    const Projection *view = projection();
    jint written[4] = {
        (jint) view->centreX,
        (jint) view->centreY,
        (jint) view->scaleX,
        (jint) view->scaleY
    };

    (*env)->SetIntArrayRegion(env, answered, 0, 4, written);
    return answered;
}

/**
 * A rectangle of the buffer as it stands, a row at a time.
 *
 * The rectangle is taken where the client asked for it, in the whole buffer rather than in the
 * part that may be drawn on, and it is not clipped.
 */
JNIEXPORT jintArray JNICALL Java_sw3d_Toolkit_readPixels(JNIEnv *env, jobject self, jint x, jint y,
                                        jint width, jint height) {
    (void) self;

    if (width <= 0 || height <= 0 || raster.pixels == NULL || raster.width <= 0 || raster.height <= 0) {
        return NULL;
    }

    int64_t total64 = (int64_t) width * (int64_t) height;
    if (total64 <= 0 || total64 > (int64_t) 0x1fffffff) {
        return NULL;
    }

    jintArray answered = (*env)->NewIntArray(env, (jsize) total64);
    if (answered == NULL) {
        return NULL;
    }

    int colStart = x < 0 ? -x : 0;
    int colEnd = x + width > raster.width ? raster.width - x : width;
    if (colStart < colEnd) {
        int copyCount = colEnd - colStart;
        for (int row = 0; row < height; row++) {
            int sy = y + row;
            if (sy < 0 || sy >= raster.height) {
                continue;
            }
            (*env)->SetIntArrayRegion(env, answered, row * width + colStart, copyCount,
                                      (const jint *) (raster.pixels
                                          + (size_t) sy * (size_t) raster.width
                                          + (size_t) (x + colStart)));
        }
    }

    return answered;
}

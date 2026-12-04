/*
 * Drawing somewhere other than the window.
 *
 * The client pairs a sprite with a buffer of distances and hands the pair over as a surface. The
 * toolkit then draws into the sprite's pixels instead of into the window's, and a rectangle can
 * be copied between the two in either direction.
 */

#include <string.h>

#include "sw3d.h"

/**
 * Points the toolkit at a surface of the client's own.
 *
 * Everything the toolkit knows about where the picture is goes with it: what may be drawn on
 * opens over the whole surface, and the middle of the picture moves to the middle of it. The
 * scale is not touched, so a surface drawn into keeps whatever scale the window was given.
 *
 * Nothing here remembers the window. The client puts the toolkit back by naming the canvas
 * again.
 */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setRenderTarget(JNIEnv *env, jobject self, jlong sprite, jlong distances) {
    (void) env;
    (void) self;

    void *surface = (void *) (intptr_t) sprite;
    void *held = (void *) (intptr_t) distances;
    if (surface == NULL) {
        return;
    }

    int width = spriteWidthOf(surface);
    int height = spriteHeightOf(surface);

    rasterBorrow(spritePixelsOf(surface), held == NULL ? NULL : distanceBufferRows(held),
        width, height);
    projectionMiddled(width, height);
}

/** 742 toolkit::start_offscreen_render accepts either attachment alone and clears both pointers on unbind. */
JNIEXPORT void JNICALL Java_sw3d_Toolkit_setAttachments(JNIEnv *env, jobject self, jlong sprite, jlong depth) {
    if (sprite != 0) {
        Java_sw3d_Toolkit_setRenderTarget(env, self, sprite, depth);
        return;
    }
    void *buffer = (void *) (intptr_t) depth;
    int width = buffer ? distanceBufferWidth(buffer) : raster.width;
    int height = buffer ? distanceBufferHeight(buffer) : raster.height;
    rasterBorrow(NULL, buffer ? distanceBufferRows(buffer) : NULL, width, height);
    projectionMiddled(width, height);
}

/**
 * One rectangle copied a row at a time between the picture being drawn and a surface.
 *
 * The colours and the distances are copied by the same walk, so a surface taken away and put
 * back covers what it covered before rather than only what was drawn over it.
 *
 * The distances have a stride of their own when they travel alone. Copied alongside the colours
 * they follow the sprite's width, and copied on their own they follow the width of the buffer
 * they were made with. Those two are the same size wherever the client makes them together, so
 * the difference only shows if it ever makes them apart.
 */
static void clipBlitRect(int *px, int *py, int *sx, int *sy, int *w, int *h,
                         int pw, int ph, int sw, int sh) {
    if (*px < 0) {
        int d = -*px;
        *px = 0;
        *sx += d;
        *w -= d;
    }
    if (*py < 0) {
        int d = -*py;
        *py = 0;
        *sy += d;
        *h -= d;
    }
    if (*sx < 0) {
        int d = -*sx;
        *sx = 0;
        *px += d;
        *w -= d;
    }
    if (*sy < 0) {
        int d = -*sy;
        *sy = 0;
        *py += d;
        *h -= d;
    }
    if (*px + *w > pw) {
        *w = pw - *px;
    }
    if (*py + *h > ph) {
        *h = ph - *py;
    }
    if (*sx + *w > sw) {
        *w = sw - *sx;
    }
    if (*sy + *h > sh) {
        *h = sh - *sy;
    }
}

static void blit(void *sprite, void *distances, int pictureX, int pictureY, int wide, int tall,
        int surfaceX, int surfaceY, int colours, int depths, int intoSurface) {
    if (sprite == NULL) {
        return;
    }

    int surfaceWidth = spriteWidthOf(sprite);
    int surfaceHeight = spriteHeightOf(sprite);
    uint32_t *surfacePixels = spritePixelsOf(sprite);
    float *surfaceDepths = distances == NULL ? NULL : distanceBufferRows(distances);

    if (tall <= 0 || wide <= 0 || raster.width <= 0 || raster.height <= 0) {
        return;
    }

    if (colours && surfacePixels != NULL && raster.pixels != NULL && surfaceWidth > 0 && surfaceHeight > 0) {
        int px = pictureX;
        int py = pictureY;
        int sx = surfaceX;
        int sy = surfaceY;
        int cw = wide;
        int ch = tall;
        clipBlitRect(&px, &py, &sx, &sy, &cw, &ch, raster.width, raster.height, surfaceWidth, surfaceHeight);

        if (cw > 0 && ch > 0) {
            int pictureStep = raster.width;
            uint32_t *picture = raster.pixels;

            for (int row = 0; row < ch; row++) {
                uint32_t *inPicture = picture
                    + (size_t) (py + row) * (size_t) pictureStep + (size_t) px;
                uint32_t *onSurface = surfacePixels
                    + (size_t) (sy + row) * (size_t) surfaceWidth + (size_t) sx;

                if (intoSurface) {
                    memmove(onSurface, inPicture, (size_t) cw * sizeof(uint32_t));
                } else {
                    memmove(inPicture, onSurface, (size_t) cw * sizeof(uint32_t));
                }
            }
        }
    }

    if (depths && surfaceDepths != NULL && raster.depths != NULL) {
        int distW = distanceBufferWidth(distances);
        int distH = distanceBufferHeight(distances);
        int surfaceStep = colours ? surfaceWidth : distW;
        int boundW = surfaceStep < distW ? surfaceStep : distW;
        int boundH = colours && surfaceHeight < distH ? surfaceHeight : distH;
        if (surfaceStep > 0 && boundW > 0 && boundH > 0) {
            int px = pictureX;
            int py = pictureY;
            int sx = surfaceX;
            int sy = surfaceY;
            int cw = wide;
            int ch = tall;
            clipBlitRect(&px, &py, &sx, &sy, &cw, &ch, raster.width, raster.height, boundW, boundH);

            if (cw > 0 && ch > 0) {
                for (int row = 0; row < ch; row++) {
                    float *inPicture = raster.depths
                        + (size_t) (py + row) * (size_t) raster.width + (size_t) px;
                    float *onSurface = surfaceDepths
                        + (size_t) (sy + row) * (size_t) surfaceStep + (size_t) sx;

                    if (intoSurface) {
                        memmove(onSurface, inPicture, (size_t) cw * sizeof(float));
                    } else {
                        memmove(inPicture, onSurface, (size_t) cw * sizeof(float));
                    }
                }
            }
        }
    }
}

/**
 * Copies a rectangle of the picture being drawn onto the surface.
 *
 * The first pair of places is read in the picture and the second is written on the surface.
 * The copy the other way names them the other way round.
 */
JNIEXPORT void JNICALL Java_sw3d_RenderTarget_copyFromPicture(JNIEnv *env, jobject self, jlong toolkit, jlong sprite,
                                  jlong distances, jint pictureX, jint pictureY, jint wide,
                                  jint tall, jint surfaceX, jint surfaceY,
                                  jboolean colours, jboolean depths) {
    (void) env;
    (void) self;
    (void) toolkit;

    blit((void *) (intptr_t) sprite, (void *) (intptr_t) distances,
        pictureX, pictureY, wide, tall, surfaceX, surfaceY, colours, depths, 1);
}

/**
 * Copies a rectangle of the surface back onto the picture being drawn.
 *
 * Here the first pair of places is read on the surface and the second is written in the picture.
 */
JNIEXPORT void JNICALL Java_sw3d_RenderTarget_copyToPicture(JNIEnv *env, jobject self, jlong toolkit, jlong sprite,
                                  jlong distances, jint surfaceX, jint surfaceY, jint wide,
                                  jint tall, jint pictureX, jint pictureY,
                                  jboolean colours, jboolean depths) {
    (void) env;
    (void) self;
    (void) toolkit;

    blit((void *) (intptr_t) sprite, (void *) (intptr_t) distances,
        pictureX, pictureY, wide, tall, surfaceX, surfaceY, colours, depths, 0);
}

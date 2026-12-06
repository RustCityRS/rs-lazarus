/*
 * The surface sw3d draws into, presented through the rs-lazarus runtime.
 *
 * Replaces surface.m (macOS/JAWT). The pixels live in linear memory, 0x00RRGGBB per pixel like the
 * original's BGRX bitmap. A present hands them to `std/src/natives/sw3d.ts`, which puts them on
 * the canvas the surface was made for; the surface holds a global reference to that canvas.
 */

#include <stdlib.h>

#include "sw3d.h"

__attribute__((import_module("lazarus_sw3d"), import_name("present")))
extern void sw3d_host_present(jobject canvas, const uint32_t *pixels, int32_t width,
                              int32_t height, int32_t srcX, int32_t srcY, int32_t srcWidth,
                              int32_t srcHeight, int32_t dstX, int32_t dstY);

struct Surface {
    uint32_t *pixels;
    int width;
    int height;
    jobject canvas;
};

static int allocPixels(Surface *surface) {
    if (surface->width <= 0 || surface->height <= 0) {
        surface->width = 0;
        surface->height = 0;
        surface->pixels = NULL;
        return 1;
    }
    int64_t count64 = (int64_t) surface->width * (int64_t) surface->height;
    if (count64 <= 0 || count64 > (int64_t) 0x1fffffff) {
        surface->width = 0;
        surface->height = 0;
        surface->pixels = NULL;
        return 0;
    }
    surface->pixels = (uint32_t *) calloc((size_t) count64, sizeof(uint32_t));
    if (surface->pixels == NULL) {
        surface->width = 0;
        surface->height = 0;
        return 0;
    }
    return 1;
}

static JNIEnv *hostEnv;

Surface *surfaceCreate(JNIEnv *env, jobject canvas, int width, int height) {
    Surface *surface = (Surface *) calloc(1, sizeof(Surface));
    if (surface == NULL) {
        return NULL;
    }

    surface->width = width;
    surface->height = height;
    if (!allocPixels(surface)) {
        free(surface);
        return NULL;
    }

    hostEnv = env;
    surface->canvas = canvas != NULL ? (*env)->NewGlobalRef(env, canvas) : NULL;
    return surface;
}

void surfaceResize(Surface *surface, int width, int height) {
    if (surface == NULL) {
        return;
    }
    if (width <= 0 || height <= 0) {
        width = 0;
        height = 0;
    }
    if (surface->width == width && surface->height == height) {
        return;
    }

    free(surface->pixels);
    surface->pixels = NULL;
    surface->width = width;
    surface->height = height;
    allocPixels(surface);
}

/* Shows the part (x, y, width, height) of the surface at (dstX, dstY) on its canvas. */
static void presentPart(Surface *surface, int x, int y, int width, int height, int dstX, int dstY) {
    if (surface == NULL || surface->pixels == NULL || surface->canvas == NULL) {
        return;
    }
    if (x < 0) {
        width += x;
        dstX -= x;
        x = 0;
    }
    if (y < 0) {
        height += y;
        dstY -= y;
        y = 0;
    }
    if (x + width > surface->width) {
        width = surface->width - x;
    }
    if (y + height > surface->height) {
        height = surface->height - y;
    }
    if (width <= 0 || height <= 0) {
        return;
    }
    sw3d_host_present(surface->canvas, surface->pixels, surface->width, surface->height, x, y, width,
                      height, dstX, dstY);
}

void surfacePresent(Surface *surface, int x, int y) {
    if (surface != NULL) {
        presentPart(surface, 0, 0, surface->width, surface->height, x, y);
    }
}

void surfaceFree(Surface *surface) {
    if (surface == NULL) {
        return;
    }

    if (surface->canvas != NULL && hostEnv != NULL) {
        (*hostEnv)->DeleteGlobalRef(hostEnv, surface->canvas);
    }
    free(surface->pixels);
    surface->pixels = NULL;
    free(surface);
}

uint32_t *surfacePixels(Surface *surface) {
    return surface != NULL ? surface->pixels : NULL;
}

int surfaceWidth(Surface *surface) {
    return surface != NULL ? surface->width : 0;
}

int surfaceHeight(Surface *surface) {
    return surface != NULL ? surface->height : 0;
}

JNIEXPORT void JNICALL Java_sw3d_Surface_create(JNIEnv *env, jobject self, jobject toolkit, jobject canvas,
                                  jint width, jint height) {
    (void) toolkit;
    setNativeId(env, self, (jlong) (intptr_t) surfaceCreate(env, canvas, width, height));
}

JNIEXPORT void JNICALL Java_sw3d_Surface_resize(JNIEnv *env, jobject self, jobject canvas, jint width, jint height) {
    (void) canvas;

    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    if (surface != NULL) {
        int active = raster.pixels != NULL && raster.pixels == surface->pixels;
        surfaceResize(surface, width, height);

        if (active) {
            rasterUse(surface->pixels, surface->width, surface->height);
        }
    }
}

/* The whole-canvas flip: the surface goes up at (x, y). */
JNIEXPORT void JNICALL Java_sw3d_Surface_present(JNIEnv *env, jobject self, jint x, jint y,
                                 jint canvasWidth, jint canvasHeight) {
    (void) canvasWidth;
    (void) canvasHeight;

    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    if (surface != NULL) {
        surfacePresent(surface, x, y);
    }
}

/**
 * 742 canvas::flip takes the AWT window bounds as well as the canvas-local destination.
 * The browser already positions and clips the canvas in that window.
 */
JNIEXPORT void JNICALL Java_sw3d_Surface_presentWindow(JNIEnv *env, jobject self, jint x, jint y,
        jint windowX, jint windowY, jint width, jint height, jint parentWidth, jint insetTop) {
    (void) windowX;
    (void) windowY;
    (void) parentWidth;
    (void) insetTop;
    presentPart((Surface *) (intptr_t) nativeIdOf(env, self), 0, 0, width, height, x, y);
}

/*
 * One changed rectangle of the surface, shown at its own place offset by (dx, dy): the client
 * calls this as K(rect.x, rect.y, rect.width, rect.height, dx, dy). The macOS original ignores it
 * and waits for the next flip; here it is shown at once.
 */
JNIEXPORT void JNICALL Java_sw3d_Surface_presentRect(JNIEnv *env, jobject self, jint x, jint y, jint width,
                                 jint height, jint dx, jint dy) {
    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    presentPart(surface, x, y, width, height, x + dx, y + dy);
}

/** 583..627: whole-canvas flip at (0, 0). */
JNIEXPORT void JNICALL Java_sw3d_Surface_presentAll(JNIEnv *env, jobject self) {
    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    if (surface != NULL) {
        surfacePresent(surface, 0, 0);
    }
}

/** 583..627: dirty-rectangle flip at (x, y, width, height) with zero offset. */
JNIEXPORT void JNICALL Java_sw3d_Surface_presentRegion(JNIEnv *env, jobject self, jint x, jint y,
                                   jint width, jint height) {
    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    presentPart(surface, x, y, width, height, x, y);
}

JNIEXPORT void JNICALL Java_sw3d_Surface_dispose(JNIEnv *env, jobject self, jboolean immediate) {
    (void) immediate;

    Surface *surface = (Surface *) (intptr_t) nativeIdOf(env, self);
    if (surface != NULL) {
        if (raster.pixels == surface->pixels) {
            rasterUse(NULL, 0, 0);
        }

        surfaceFree(surface);
        setNativeId(env, self, 0);
    }
}

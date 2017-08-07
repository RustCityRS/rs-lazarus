// Copied by rs-lazarus from its std/src/java/awt/Image.ts into the Old School RuneScape (rev 152)
// client (built 2017-08-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Graphics } from './Graphics';
import { Graphics2D } from './Graphics2D';
import type { ImageObserver } from './image/ImageObserver';

// java.awt.Image
export class Image {
    width = 0;
    height = 0;
    imageData: ImageData | null = null;
    rgbaBytes: Uint8ClampedArray | null = null;
    decodePromise: Promise<void> | null = null;
    decodeFailed = false;
    protected offscreenCtx: CanvasRenderingContext2D | null = null;
    private uploadCtx: CanvasRenderingContext2D | null = null;
    private uploadedPixels: ImageData | null = null;

    // java.awt.Image.getWidth(Ljava/awt/image/ImageObserver;)I
    getWidth(_observer?: ImageObserver | null): number {
        return this.width | 0;
    }

    // java.awt.Image.getHeight(Ljava/awt/image/ImageObserver;)I
    getHeight(_observer?: ImageObserver | null): number {
        return this.height | 0;
    }

    /** Allocates browser storage for an offscreen AWT image on the page or in a worker. */
    private createContext(): CanvasRenderingContext2D | null {
        if (this.width <= 0 || this.height <= 0) {
            return null;
        }
        const canvas = typeof document !== 'undefined'
            ? document.createElement('canvas')
            : typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(this.width, this.height) : null;
        if (canvas === null) {
            return null;
        }
        canvas.width = this.width;
        canvas.height = this.height;
        return canvas.getContext('2d', { willReadFrequently: true }) as CanvasRenderingContext2D | null;
    }

    // java.awt.Image.getGraphics()Ljava/awt/Graphics;
    getGraphics(): Graphics {
        if (this.offscreenCtx === null) {
            this.offscreenCtx = this.createContext();
            if (this.imageData !== null) {
                this.offscreenCtx?.putImageData(this.imageData, 0, 0);
            }
        }
        return new Graphics2D(this.offscreenCtx);
    }

    /** Toolkit images and offscreen drawings can be composited directly by Java 2D. */
    $hasDrawingSurface(): boolean {
        return this.readImageData === Image.prototype.readImageData &&
            (this.offscreenCtx !== null || this.imageData !== null);
    }

    /** Provides a CanvasImageSource for Java 2D composition. Raster producers may change each frame. */
    $drawingSurface(ctx: CanvasRenderingContext2D): CanvasImageSource | null {
        const baseImage = this.readImageData === Image.prototype.readImageData;
        if (baseImage && this.offscreenCtx !== null) {
            return this.offscreenCtx.canvas;
        }
        const pixels = this.readImageData(ctx, 0, 0, this.width, this.height);
        if (pixels === null) {
            return null;
        }
        if (this.uploadCtx === null || this.uploadCtx.canvas.width !== pixels.width ||
            this.uploadCtx.canvas.height !== pixels.height) {
            this.uploadCtx = this.createContext();
            this.uploadedPixels = null;
        }
        if (this.uploadCtx === null) {
            return null;
        }
        if (!baseImage || this.uploadedPixels !== pixels) {
            this.uploadCtx.putImageData(pixels, 0, 0);
            this.uploadedPixels = pixels;
        }
        return this.uploadCtx.canvas;
    }

    // Reads browser canvas pixels into the java.awt.Image backing raster.
    syncRgbaFromOffscreen(): boolean {
        if (this.offscreenCtx !== null && this.width > 0 && this.height > 0) {
            const idata = this.offscreenCtx.getImageData(0, 0, this.width, this.height);
            this.imageData = idata;
            this.rgbaBytes = idata.data;
            return true;
        }
        return false;
    }

    // java.awt.Image.flush()V
    flush(): void {
        this.offscreenCtx = null;
        this.uploadCtx = null;
        this.uploadedPixels = null;
    }

    // Makes the java.awt.Image raster available to the browser drawing context.
    prepare(_observer: ImageObserver | null): boolean {
        return !this.decodeFailed && this.width >= 0 && this.height >= 0;
    }

    // Reads the java.awt.Image pixels as browser ImageData.
    readImageData(
        _ctx: CanvasRenderingContext2D,
        _x: number,
        _y: number,
        _width: number,
        _height: number,
    ): ImageData | null {
        this.syncRgbaFromOffscreen();
        return this.imageData;
    }
}

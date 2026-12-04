import { Graphics } from './Graphics';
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

    // java.awt.Image.getWidth(Ljava/awt/image/ImageObserver;)I
    getWidth(_observer?: ImageObserver | null): number {
        return this.width | 0;
    }

    // java.awt.Image.getHeight(Ljava/awt/image/ImageObserver;)I
    getHeight(_observer?: ImageObserver | null): number {
        return this.height | 0;
    }

    // java.awt.Image.getGraphics()Ljava/awt/Graphics;
    getGraphics(): Graphics {
        if (this.offscreenCtx === null && this.width > 0 && this.height > 0) {
            // a worker has no document, but has OffscreenCanvas
            const c =
                typeof document !== 'undefined'
                    ? document.createElement('canvas')
                    : typeof OffscreenCanvas !== 'undefined'
                        ? new OffscreenCanvas(this.width, this.height)
                        : null;
            if (c !== null) {
                c.width = this.width;
                c.height = this.height;
                // read back on every drawImage of this image (readImageData), so kept in CPU memory
                this.offscreenCtx = c.getContext('2d', { willReadFrequently: true }) as CanvasRenderingContext2D | null;
            }
        }
        return new Graphics(this.offscreenCtx);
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

import type { Image } from '../Image';

// java.awt.image.PixelGrabber
export class PixelGrabber {
    private readonly img: Image | null;
    private readonly x: number;
    private readonly y: number;
    private readonly w: number;
    private readonly h: number;
    private readonly pix: Int32Array | null;
    private readonly off: number;
    private readonly scansize: number;

    // java.awt.image.PixelGrabber.<init>(Ljava/awt/Image;IIII[III)V
    constructor(
        img: Image | null,
        x: number,
        y: number,
        w: number,
        h: number,
        pix: Int32Array | null,
        off: number,
        scansize: number,
    ) {
        this.img = img;
        this.x = x;
        this.y = y;
        this.w = w;
        this.h = h;
        this.pix = pix;
        this.off = off;
        this.scansize = scansize;
    }

    // java.awt.image.PixelGrabber.grabPixels()Z
    grabPixels(): boolean {
        if (!this.img || !this.pix) return false;
        this.img.syncRgbaFromOffscreen();
        if (!this.img.rgbaBytes) return false;
        const src = this.img.rgbaBytes;
        const imgW = this.img.width;
        for (let row = 0; row < this.h; row++) {
            let dstIdx = this.off + row * this.scansize;
            let srcIdx = ((this.y + row) * imgW + this.x) * 4;
            for (let col = 0; col < this.w; col++) {
                const r = src[srcIdx++];
                const g = src[srcIdx++];
                const b = src[srcIdx++];
                const a = src[srcIdx++];
                this.pix[dstIdx++] = ((a << 24) | (r << 16) | (g << 8) | b) | 0;
            }
        }
        return true;
    }
}

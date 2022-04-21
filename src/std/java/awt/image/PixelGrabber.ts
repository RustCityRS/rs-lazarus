// Copied by rs-lazarus from its std/src/java/awt/image/PixelGrabber.ts into the Old School
// RuneScape (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Image } from '../Image';
import { BufferedImage } from './BufferedImage';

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
        const img = this.img;
        const pixels = this.pix;
        if (!img || !pixels || img.decodeFailed) {
            return false;
        }
        const fromCanvas = img.syncRgbaFromOffscreen();
        const src = img.rgbaBytes;
        const x = Math.max(0, this.x);
        const y = Math.max(0, this.y);
        const width = (this.w < 0 ? img.width : Math.min(img.width, this.x + this.w)) - x;
        const height = (this.h < 0 ? img.height : Math.min(img.height, this.y + this.h)) - y;
        if (width <= 0 || height <= 0) {
            return src !== null || img instanceof BufferedImage;
        }
        const offset = this.off + (y - this.y) * this.scansize + (x - this.x);
        if (!fromCanvas && img instanceof BufferedImage) {
            img.getRGB(x, y, width, height, pixels, offset, this.scansize);
            return true;
        }
        if (src === null) {
            return false;
        }
        for (let row = 0; row < height; row++) {
            let dstIdx = offset + row * this.scansize;
            let srcIdx = ((y + row) * img.width + x) * 4;
            for (let col = 0; col < width; col++) {
                const r = src[srcIdx++];
                const g = src[srcIdx++];
                const b = src[srcIdx++];
                const a = src[srcIdx++];
                pixels[dstIdx++] = ((a << 24) | (r << 16) | (g << 8) | b) | 0;
            }
        }
        return true;
    }
}

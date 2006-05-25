// Copied by rs-lazarus from its std/src/java/awt/image/IndexColorModel.ts into the RuneScape
// Classic (rev 203.2) client (built 2006-05-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { ColorModel } from './ColorModel';

// java.awt.image.IndexColorModel: a palette of up to 2^bits ARGB colors.
export class IndexColorModel extends ColorModel {
    /** ARGB per palette index. */
    private readonly palette: Int32Array;
    private readonly bits: number;

    // java.awt.image.IndexColorModel.<init>(II[B[B[B)V
    // java.awt.image.IndexColorModel.<init>(II[B[B[BI)V
    // java.awt.image.IndexColorModel.<init>(II[B[B[B[B)V
    constructor(
        bits: number,
        size: number,
        r: Int8Array | null,
        g: Int8Array | null,
        b: Int8Array | null,
        alphaOrTransparent?: Int8Array | number | null,
    ) {
        super();
        this.bits = bits | 0;
        const count = Math.max(0, size | 0);
        const red = r!;
        const green = g!;
        const blue = b!;
        this.palette = new Int32Array(count);
        for (let i = 0; i < count; i++) {
            let alpha = 0xff;
            if (alphaOrTransparent instanceof Int8Array) {
                alpha = alphaOrTransparent[i] & 0xff;
            } else if (typeof alphaOrTransparent === 'number' && alphaOrTransparent === i) {
                alpha = 0;
            }
            this.palette[i] = (alpha << 24) | ((red[i] & 0xff) << 16) | ((green[i] & 0xff) << 8) | (blue[i] & 0xff);
        }
    }

    // java.awt.image.IndexColorModel.getMapSize()I
    getMapSize(): number {
        return this.palette.length;
    }

    // java.awt.image.ColorModel.getPixelSize()I
    getPixelSize(): number {
        return this.bits;
    }

    // java.awt.image.IndexColorModel.getRGB(I)I
    override getRGB(pixel: number): number {
        return this.palette[pixel & 0xff] ?? 0;
    }

    // java.awt.image.IndexColorModel.getRed(I)I
    getRed(pixel: number): number {
        return (this.getRGB(pixel) >>> 16) & 0xff;
    }

    // java.awt.image.IndexColorModel.getGreen(I)I
    getGreen(pixel: number): number {
        return (this.getRGB(pixel) >>> 8) & 0xff;
    }

    // java.awt.image.IndexColorModel.getBlue(I)I
    getBlue(pixel: number): number {
        return this.getRGB(pixel) & 0xff;
    }

    // java.awt.image.IndexColorModel.getAlpha(I)I
    getAlpha(pixel: number): number {
        return (this.getRGB(pixel) >>> 24) & 0xff;
    }
}

// Copied by rs-lazarus from its std/src/java/awt/image/DirectColorModel.ts into the Old School
// RuneScape (rev 214) client (built 2023-06-01), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { ColorModel } from './ColorModel';
import { SampleModel } from './SampleModel';

// java.awt.image.DirectColorModel
export class DirectColorModel extends ColorModel {
    private readonly redShift: number;
    private readonly greenShift: number;
    private readonly blueShift: number;

    public readonly bits: number;
    public readonly rmask: number;
    public readonly gmask: number;
    public readonly bmask: number;

    // java.awt.image.DirectColorModel.<init>(IIII)V
    constructor(bits: number, rmask: number, gmask: number, bmask: number) {
        super();
        this.bits = bits;
        this.rmask = rmask;
        this.gmask = gmask;
        this.bmask = bmask;
        this.redShift = 31 - Math.clz32(rmask & -rmask);
        this.greenShift = 31 - Math.clz32(gmask & -gmask);
        this.blueShift = 31 - Math.clz32(bmask & -bmask);
    }

    // java.awt.image.DirectColorModel.getRGB(I)I
    override getRGB(pixel: number): number {
        const r = (pixel & this.rmask) >>> this.redShift;
        const g = (pixel & this.gmask) >>> this.greenShift;
        const b = (pixel & this.bmask) >>> this.blueShift;
        return 0xff000000 | (r << 16) | (g << 8) | b;
    }

    // java.awt.image.ColorModel.createCompatibleSampleModel(II)Ljava/awt/image/SampleModel;
    override createCompatibleSampleModel(w: number, h: number): SampleModel {
        return new SampleModel(w | 0, h | 0);
    }
}

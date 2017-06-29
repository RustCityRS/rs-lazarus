// Copied by rs-lazarus from its std/src/java/awt/image/ColorModel.ts into the Old School RuneScape
// (rev 147) client (built 2017-06-29), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { SampleModel } from './SampleModel';

// java.awt.image.ColorModel
export class ColorModel {
    // java.awt.image.ColorModel.getRGB(I)I
    getRGB(pixel: number): number {
        return 0xff000000 | (pixel & 0xffffff);
    }

    // java.awt.image.ColorModel.createCompatibleSampleModel(II)Ljava/awt/image/SampleModel;
    createCompatibleSampleModel(w: number, h: number): SampleModel {
        return new SampleModel(w | 0, h | 0);
    }
}

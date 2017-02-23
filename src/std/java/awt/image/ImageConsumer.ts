// Copied by rs-lazarus from its std/src/java/awt/image/ImageConsumer.ts into the Old School
// RuneScape (rev 135) client (built 2017-02-23), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Hashtable } from '../../util/Hashtable';
import type { ColorModel } from './ColorModel';

// java.awt.image.ImageConsumer
export interface ImageConsumer {
    // java.awt.image.ImageConsumer.setDimensions(II)V
    setDimensions(width: number, height: number): void;
    // java.awt.image.ImageConsumer.setProperties(Ljava/util/Hashtable;)V
    setProperties(props: Hashtable | null): void;
    // java.awt.image.ImageConsumer.setColorModel(Ljava/awt/image/ColorModel;)V
    setColorModel(model: ColorModel | null): void;
    // java.awt.image.ImageConsumer.setHints(I)V
    setHints(hintflags: number): void;
    // java.awt.image.ImageConsumer.setPixels(IIIILjava/awt/image/ColorModel;[III)V
    setPixels(
        x: number,
        y: number,
        w: number,
        h: number,
        model: ColorModel | null,
        pixels: Int32Array | null,
        off: number,
        scansize: number,
    ): void;
    // java.awt.image.ImageConsumer.imageComplete(I)V
    imageComplete(status: number): void;
}

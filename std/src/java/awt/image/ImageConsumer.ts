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

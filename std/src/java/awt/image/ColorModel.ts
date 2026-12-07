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

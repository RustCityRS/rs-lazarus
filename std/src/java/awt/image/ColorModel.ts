// java.awt.image.ColorModel
export class ColorModel {
    // java.awt.image.ColorModel.getRGB(I)I
    getRGB(pixel: number): number {
        return 0xff000000 | (pixel & 0xffffff);
    }
}

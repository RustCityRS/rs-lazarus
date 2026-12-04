// java.awt.image.SampleModel
export class SampleModel {
    // java.awt.image.SampleModel.width:I
    public readonly width: number;
    // java.awt.image.SampleModel.height:I
    public readonly height: number;

    // Initialises the dimensions used by the java.awt.image.SampleModel shim.
    constructor(width: number, height: number) {
        this.width = width;
        this.height = height;
    }
}

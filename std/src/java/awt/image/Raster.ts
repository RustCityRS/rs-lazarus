import type { Point } from '../Point';
import type { DataBuffer } from './DataBuffer';
import type { SampleModel } from './SampleModel';

// java.awt.image.Raster
export class Raster {
    // java.awt.image.Raster.sampleModel:Ljava/awt/image/SampleModel;
    public readonly sampleModel: SampleModel | null;
    // java.awt.image.Raster.dataBuffer:Ljava/awt/image/DataBuffer;
    public readonly dataBuffer: DataBuffer | null;

    constructor(sampleModel: SampleModel | null, dataBuffer: DataBuffer | null) {
        this.sampleModel = sampleModel;
        this.dataBuffer = dataBuffer;
    }

    // java.awt.image.Raster.createWritableRaster(Ljava/awt/image/SampleModel;Ljava/awt/image/DataBuffer;Ljava/awt/Point;)Ljava/awt/image/WritableRaster;
    static createWritableRaster(
        sm: SampleModel | null,
        db: DataBuffer | null,
        _location: Point | null,
    ): Raster {
        return new Raster(sm, db);
    }
}

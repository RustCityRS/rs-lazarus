// Copied by rs-lazarus from its std/src/java/awt/image/Raster.ts into the Old School RuneScape (rev
// 140) client (built 2017-04-24), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { refreshKept } from '../../../jvm/kept-arrays';
import type { Point } from '../Point';
import type { DataBuffer } from './DataBuffer';
import { DataBufferInt } from './DataBufferInt';
import type { SampleModel } from './SampleModel';

// java.awt.image.Raster
export class Raster {
    // java.awt.image.Raster.sampleModel:Ljava/awt/image/SampleModel;
    public readonly sampleModel: SampleModel | null;
    // java.awt.image.Raster.dataBuffer:Ljava/awt/image/DataBuffer;
    public readonly dataBuffer: DataBuffer | null;

    // Retains sample storage for Raster.createWritableRaster and BufferedImage.getRaster.
    // Constructs a java.awt.image.Raster view over its sample model and data buffer.
    constructor(sampleModel: SampleModel | null, dataBuffer: DataBuffer | null, private readonly bands = 3) {
        this.sampleModel = sampleModel;
        this.dataBuffer = dataBuffer;
    }

    // Copies raster samples for java.awt.image.BufferedImage.getData()Ljava/awt/image/Raster;.
    copy(): Raster {
        const data = this.dataBuffer instanceof DataBufferInt ? this.dataBuffer.data : null;
        refreshKept(data);
        return new Raster(this.sampleModel, new DataBufferInt(data?.slice() ?? null), this.bands);
    }

    // java.awt.image.Raster.getPixels(IIII[I)[I
    getPixels(x: number, y: number, width: number, height: number, dest: Int32Array | null): Int32Array {
        const pixels = this.dataBuffer instanceof DataBufferInt ? this.dataBuffer.data : null;
        const sample = this.sampleModel;
        if (!sample || !pixels || x < 0 || y < 0 || width < 0 || height < 0 || x + width > sample.width || y + height > sample.height) {
            throw new RangeError('Raster bounds');
        }
        if (width > 0 && height > 0) refreshKept(pixels, y * sample.width + x, (y + height - 1) * sample.width + x + width);
        const out = dest ?? new Int32Array(width * height * this.bands);
        if (out.length < width * height * this.bands) {
            throw new RangeError('Pixel array too small');
        }
        let i = 0;
        for (let row = 0; row < height; row++) {
            for (let col = 0; col < width; col++) {
                const p = pixels[(y + row) * sample.width + x + col];
                out[i++] = (p >>> 16) & 255;
                if (this.bands >= 3) {
                    out[i++] = (p >>> 8) & 255;
                    out[i++] = p & 255;
                }
                if (this.bands === 2 || this.bands === 4) {
                    out[i++] = p >>> 24;
                }
            }
        }
        return out;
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

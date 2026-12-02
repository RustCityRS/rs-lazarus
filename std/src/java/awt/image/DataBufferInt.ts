import { DataBuffer } from './DataBuffer';

// java.awt.image.DataBufferInt
export class DataBufferInt extends DataBuffer {
    // java.awt.image.DataBufferInt.data:[I
    public readonly data: Int32Array | null;
    // java.awt.image.DataBuffer.size:I
    public readonly size: number;

    // java.awt.image.DataBufferInt.<init>([II)V
    constructor(data: Int32Array | null, size: number = data?.length ?? 0) {
        super();
        this.data = data;
        this.size = size;
    }
}

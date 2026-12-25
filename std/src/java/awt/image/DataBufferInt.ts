import { DataBuffer } from './DataBuffer';

// java.awt.image.DataBufferInt
export class DataBufferInt extends DataBuffer {
    // java.awt.image.DataBufferInt.<init>([II)V
    constructor(public readonly data: Int32Array | null, public readonly size: number = data?.length ?? 0) {
        super();
    }
}

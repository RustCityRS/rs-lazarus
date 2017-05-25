// Copied by rs-lazarus from its std/src/java/awt/image/DataBufferInt.ts into the Old School
// RuneScape (rev 142) client (built 2017-05-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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

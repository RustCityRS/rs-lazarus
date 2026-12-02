import { FilterOutputStream } from './FilterOutputStream';

// java.io.DataOutputStream
export class DataOutputStream extends FilterOutputStream {
    // java.io.DataOutputStream.writeInt(I)V
    writeInt(v: number): void {
        const buf = new Int8Array([
            (v >>> 24) & 0xff,
            (v >>> 16) & 0xff,
            (v >>> 8) & 0xff,
            v & 0xff,
        ]);
        this.write(buf, 0, 4);
    }
}

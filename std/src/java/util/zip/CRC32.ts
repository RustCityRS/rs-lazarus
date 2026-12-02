import { requireNonNull } from '../../../jvm/arrays';

const CRC32_TABLE = new Int32Array(256);
for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
        c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    CRC32_TABLE[i] = c;
}

// java.util.zip.CRC32
export class CRC32 {
    // java.util.zip.CRC32.crc:I
    private crc = 0;

    // java.util.zip.CRC32.reset()V
    reset(): void {
        this.crc = 0;
    }

    // java.util.zip.CRC32.update([BII)V
    update(bytes: Int8Array | null, off = 0, len?: number): void {
        const b = requireNonNull(bytes);
        let c = ~this.crc;
        const start = off | 0;
        const end = (start + (len ?? b.length - start)) | 0;
        for (let i = start; i < end; i++) {
            c = CRC32_TABLE[(c ^ b[i]) & 0xff] ^ (c >>> 8);
        }
        this.crc = ~c;
    }

    // java.util.zip.CRC32.getValue()J
    getValue(): bigint {
        return BigInt(this.crc >>> 0);
    }
}

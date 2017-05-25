// Copied by rs-lazarus from its std/src/java/util/zip/CRC32.ts into the Old School RuneScape (rev
// 142) client (built 2017-05-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../../jvm';
import { ArrayIndexOutOfBoundsException } from '../../lang/ArrayIndexOutOfBoundsException';

// Reflected IEEE CRC-32. Row n includes n additional zero bytes after the input byte.
const CRC32_TABLE = new Int32Array(8 * 256);
for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
        c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    CRC32_TABLE[i] = c;
}
for (let i = 256; i < CRC32_TABLE.length; i++) {
    const c = CRC32_TABLE[i - 256];
    CRC32_TABLE[i] = CRC32_TABLE[c & 255] ^ (c >>> 8);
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
        const end = start + (len ?? b.length - start);
        if (start < 0 || end < start || end > b.length) {
            throw new ArrayIndexOutOfBoundsException();
        }
        let i = start;
        for (; i + 8 <= end; i += 8) {
            c = CRC32_TABLE[1792 + ((c ^ b[i]) & 255)] ^ CRC32_TABLE[1536 + (((c >>> 8) ^ b[i + 1]) & 255)]
                ^ CRC32_TABLE[1280 + (((c >>> 16) ^ b[i + 2]) & 255)] ^ CRC32_TABLE[1024 + (((c >>> 24) ^ b[i + 3]) & 255)]
                ^ CRC32_TABLE[768 + (b[i + 4] & 255)] ^ CRC32_TABLE[512 + (b[i + 5] & 255)]
                ^ CRC32_TABLE[256 + (b[i + 6] & 255)] ^ CRC32_TABLE[b[i + 7] & 255];
        }
        for (; i < end; i++) {
            c = CRC32_TABLE[(c ^ b[i]) & 0xff] ^ (c >>> 8);
        }
        this.crc = ~c;
    }

    // java.util.zip.CRC32.getValue()J
    getValue(): bigint {
        return BigInt(this.crc >>> 0);
    }
}

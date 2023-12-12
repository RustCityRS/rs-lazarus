// Copied by rs-lazarus from its std/src/java/io/DataOutputStream.ts into the Old School RuneScape
// (rev 219) client (built 2023-12-12), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { FilterOutputStream } from './FilterOutputStream';

// java.io.DataOutputStream
export class DataOutputStream extends FilterOutputStream {
    // java.io.DataOutputStream.writeByte(I)V
    writeByte(value: number): void {
        this.write(value);
    }

    // java.io.DataOutputStream.writeShort(I)V
    writeShort(value: number): void {
        this.write(Int8Array.of(value >>> 8, value), 0, 2);
    }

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

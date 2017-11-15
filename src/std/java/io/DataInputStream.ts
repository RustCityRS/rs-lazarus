// Copied by rs-lazarus from its std/src/java/io/DataInputStream.ts into the Old School RuneScape
// (rev 159) client (built 2017-11-15), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { FilterInputStream } from './FilterInputStream';
import { IOException } from './IOException';

// java.io.DataInputStream
export class DataInputStream extends FilterInputStream {
    // java.io.DataInputStream.readFully([B)V
    // java.io.DataInputStream.readFully([BII)V
    async readFully(b: Int8Array | null, off = 0, len?: number): Promise<void> {
        if (b === null) {
            throw new TypeError('NullPointerException');
        }
        const target = len ?? b.length - off;
        let readTotal = 0;
        while (readTotal < target) {
            const n = await this.read(b, off + readTotal, target - readTotal);
            if (n < 0) {
                throw new IOException('EOF');
            }
            readTotal += n;
        }
    }

    // java.io.DataInputStream.readInt()I
    async readInt(): Promise<number> {
        const b0 = await this.read();
        const b1 = await this.read();
        const b2 = await this.read();
        const b3 = await this.read();
        if ((b0 | b1 | b2 | b3) < 0) {
            throw new IOException('EOF');
        }
        return ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) | 0;
    }

    // java.io.DataInputStream.readLine()Ljava/lang/String;
    async readLine(): Promise<string | null> {
        let out = '';
        while (true) {
            const c = await this.read();
            if (c === -1) {
                return out.length === 0 ? null : out;
            }
            if (c === 10) {
                return out;
            }
            if (c !== 13) {
                out += String.fromCharCode(c);
            }
        }
    }
}

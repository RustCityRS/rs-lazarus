// Copied by rs-lazarus from its std/src/java/io/OutputStream.ts into the Old School RuneScape (rev
// 169) client (built 2018-04-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { NullPointerException } from '../lang/NullPointerException';
import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';

// java.io.OutputStream
export abstract class OutputStream {
    // java.io.OutputStream.<init>()V
    $jdkInit(..._args: unknown[]): void {
    }

    // java.io.OutputStream.write(I)V
    // java.io.OutputStream.write([B)V
    // java.io.OutputStream.write([BII)V
    write(b: Int8Array | number | null, off?: number, len?: number): void {
        if (typeof b === 'number') {
            this.writeByteValue(b);
        } else if (off === undefined) {
            this.writeBytes(b);
        } else {
            this.writeRange(b, off, len!);
        }
    }

    // java.io.OutputStream.write(I)V
    writeByteValue(_b: number): void {
        throw new Error('Abstract output stream');
    }

    // java.io.OutputStream.write([B)V
    writeBytes(b: Int8Array | null): void {
        if (!b) {
            throw new NullPointerException();
        }
        this.writeRange(b, 0, b.length);
    }

    // java.io.OutputStream.write([BII)V
    writeRange(b: Int8Array | null, off: number, len: number): void {
        if (b === null) {
            throw new NullPointerException();
        }
        if (off < 0 || len < 0 || off > b.length - len) {
            throw new IndexOutOfBoundsException();
        }
        for (let i = 0; i < len; i++) {
            this.writeByteValue(b[off + i]);
        }
    }

    // java.io.OutputStream.flush()V
    flush(): void {
    }

    // java.io.OutputStream.close()V
    close(): void {
    }
}

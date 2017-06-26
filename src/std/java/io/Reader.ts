// Copied by rs-lazarus from its std/src/java/io/Reader.ts into the Old School RuneScape (rev 146)
// client (built 2017-06-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from './IOException';
import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';
import { NullPointerException } from '../lang/NullPointerException';

// java.io.Reader
export abstract class Reader {
    // Implements the single UTF-16 code unit operation behind java.io.Reader.read()I.
    protected abstract readUnit(): number;

    // java.io.Reader.read()I
    // java.io.Reader.read([CII)I
    read(buffer?: Uint16Array | null, offset = 0, length?: number): number {
        if (buffer === undefined) {
            return this.readUnit();
        }
        if (buffer === null) {
            throw new NullPointerException();
        }
        const count = length ?? buffer.length;
        if (offset < 0 || count < 0 || offset > buffer.length - count) {
            throw new IndexOutOfBoundsException();
        }
        for (let i = 0; i < count; i++) {
            const c = this.readUnit();
            if (c < 0) {
                return i || -1;
            }
            buffer[offset + i] = c;
        }
        return count;
    }

    // java.io.Reader.markSupported()Z
    markSupported(): boolean {
        return false;
    }

    // java.io.Reader.mark(I)V
    mark(_limit: number): void {
        throw new IOException('mark() not supported');
    }

    // java.io.Reader.reset()V
    reset(): void {
        throw new IOException('reset() not supported');
    }

    // java.io.Reader.close()V
    close(): void {
    }
}

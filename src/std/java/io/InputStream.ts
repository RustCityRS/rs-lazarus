// Copied by rs-lazarus from its std/src/java/io/InputStream.ts into the Old School RuneScape (rev
// 118) client (built 2016-07-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from './IOException';
import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';
import { NullPointerException } from '../lang/NullPointerException';

// java.io.InputStream
export abstract class InputStream {
    // java.io.InputStream.<init>()V
    $jdkInit(..._args: unknown[]): void {
    }

    // java.io.InputStream.read()I
    // java.io.InputStream.read([B)I
    // java.io.InputStream.read([BII)I
    read(b?: Int8Array | null, off?: number, len?: number): number | Promise<number> {
        if (b === undefined) {
            return this.readByteValue();
        }
        if (off === undefined) {
            return this.readBytes(b);
        }
        return this.readRange(b, off, len!);
    }

    // java.io.InputStream.read()I
    readByteValue(): number | Promise<number> {
        throw new IOException('Abstract input stream');
    }

    // java.io.InputStream.read([B)I
    readBytes(b: Int8Array | null): number | Promise<number> {
        if (b === null) {
            throw new NullPointerException();
        }
        return this.readRange(b, 0, b.length);
    }

    // java.io.InputStream.read([BII)I
    readRange(b: Int8Array | null, off: number, len: number): number | Promise<number> {
        return this.readDefaultRange(b, off, len);
    }

    // Implements the repeated single-byte reads of java.io.InputStream.read([BII)I.
    private async readDefaultRange(b: Int8Array | null, off: number, len: number): Promise<number> {
        if (b === null) {
            throw new NullPointerException();
        }
        if (off < 0 || len < 0 || off > b.length - len) {
            throw new IndexOutOfBoundsException();
        }
        if (!len) {
            return 0;
        }
        let n = 0;
        try {
            for (; n < len; n++) {
                const value = await this.read();
                if (value < 0) {
                    return n || -1;
                }
                b[off + n] = value;
            }
        } catch (e) {
            if (!n || !(e instanceof IOException)) {
                throw e;
            }
        }
        return n;
    }

    // java.io.InputStream.available()I
    available(): number {
        return 0;
    }

    // java.io.InputStream.close()V
    close(): void {
    }
}

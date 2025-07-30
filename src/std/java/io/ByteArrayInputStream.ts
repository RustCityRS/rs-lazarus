// Copied by rs-lazarus from its std/src/java/io/ByteArrayInputStream.ts into the Old School
// RuneScape (rev 232) client (built 2025-07-30), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';
import { NullPointerException } from '../lang/NullPointerException';
import { InputStream } from './InputStream';

// java.io.ByteArrayInputStream
export class ByteArrayInputStream extends InputStream {
    // java.io.ByteArrayInputStream.buf:[B
    private readonly buf: Int8Array;
    // java.io.ByteArrayInputStream.pos:I
    private pos: number;
    // java.io.ByteArrayInputStream.mark:I
    private marked: number;
    // java.io.ByteArrayInputStream.count:I
    private readonly count: number;

    // java.io.ByteArrayInputStream.<init>([B)V
    // java.io.ByteArrayInputStream.<init>([BII)V
    constructor(data: Int8Array | null, offset = 0, length?: number) {
        super();
        if (data === null) {
            throw new NullPointerException();
        }
        this.buf = data;
        this.pos = offset | 0;
        this.marked = this.pos;
        this.count =
            length === undefined
                ? data.length
                : Math.min(data.length, (this.pos + length) | 0);
    }

    /** Returns a zero-copy unsigned view of the remaining bytes and advances position to EOF. */
    readAllRemainingSync(): Uint8Array {
        const len = Math.max(0, this.count - this.pos);
        const view = new Uint8Array(this.buf.buffer, this.buf.byteOffset + this.pos, len);
        this.pos = this.count;
        return view;
    }

    // java.io.ByteArrayInputStream.read()I
    // java.io.InputStream.read([B)I
    // java.io.ByteArrayInputStream.read([BII)I
    override read(b?: Int8Array | null, off = 0, len?: number): number {
        if (b === undefined) {
            return this.readByteValue();
        }
        if (b === null) {
            throw new NullPointerException();
        }
        return this.readRange(b, off, len ?? b.length);
    }

    // java.io.ByteArrayInputStream.read()I
    override readByteValue(): number {
        return this.pos < this.count ? this.buf[this.pos++] & 255 : -1;
    }

    // java.io.ByteArrayInputStream.read([BII)I
    override readRange(b: Int8Array | null, off: number, len: number): number {
        if (b === null) {
            throw new NullPointerException();
        }
        if (off < 0 || len < 0 || off > b.length - len) {
            throw new IndexOutOfBoundsException();
        }
        if (this.pos >= this.count) {
            return -1;
        }
        const count = Math.min(len, this.count - this.pos);
        b.set(this.buf.subarray(this.pos, this.pos + count), off);
        this.pos += count;
        return count;
    }

    // java.io.ByteArrayInputStream.skip(J)J
    skip(n: bigint): bigint {
        const remaining = BigInt((this.count - this.pos) | 0);
        const skipped = n >= remaining ? remaining : n > 0n ? n : 0n;
        this.pos += Number(skipped);
        return skipped;
    }

    // java.io.ByteArrayInputStream.markSupported()Z
    markSupported(): boolean {
        return true;
    }

    // java.io.ByteArrayInputStream.mark(I)V
    mark(_readAheadLimit: number): void {
        this.marked = this.pos;
    }

    // java.io.ByteArrayInputStream.reset()V
    reset(): void {
        this.pos = this.marked;
    }

    // java.io.ByteArrayInputStream.available()I
    override available(): number {
        return this.count - this.pos;
    }
}

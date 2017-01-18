// Copied by rs-lazarus from its std/src/java/io/ByteArrayOutputStream.ts into the Old School
// RuneScape (rev 131) client (built 2017-01-18), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { OutputStream } from './OutputStream';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';
import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';

// java.io.ByteArrayOutputStream
export class ByteArrayOutputStream extends OutputStream {
    // java.io.ByteArrayOutputStream.buf:[B
    buf: Int8Array | null = null;
    // java.io.ByteArrayOutputStream.count:I
    count = 0;

    // java.io.ByteArrayOutputStream.<init>()V
    // java.io.ByteArrayOutputStream.<init>(I)V
    constructor(size = 32) {
        super();
        this.$jdkInit(size);
    }

    // java.io.ByteArrayOutputStream.<init>()V
    // java.io.ByteArrayOutputStream.<init>(I)V
    override $jdkInit(size = 32): void {
        if (size < 0) {
            throw new IllegalArgumentException('Negative initial size: ' + size);
        }
        this.buf = new Int8Array(size);
        this.count = 0;
    }

    // java.io.ByteArrayOutputStream.write(I)V
    // java.io.ByteArrayOutputStream.write([B)V
    // java.io.ByteArrayOutputStream.write([BII)V
    override write(value: number | Int8Array | null, offset = 0, length?: number): void {
        if (value === null) {
            throw new NullPointerException();
        }
        const n = typeof value === 'number' ? 1 : length ?? value.length;
        if (typeof value !== 'number' && (offset < 0 || n < 0 || offset > value.length - n)) {
            throw new IndexOutOfBoundsException();
        }
        if (this.buf === null) {
            throw new NullPointerException();
        }
        const end = this.count + n;
        if (end > this.buf.length) {
            const grown = new Int8Array(Math.max(end, this.buf.length * 2));
            grown.set(this.buf.subarray(0, this.count));
            this.buf = grown;
        }
        if (typeof value === 'number') {
            this.buf[this.count] = value;
        } else {
            this.buf.set(value.subarray(offset, offset + n), this.count);
        }
        this.count = end;
    }

    // java.io.ByteArrayOutputStream.size()I
    size(): number {
        return this.count;
    }

    // java.io.ByteArrayOutputStream.reset()V
    reset(): void {
        this.count = 0;
    }

    // java.io.ByteArrayOutputStream.toByteArray()[B
    toByteArray(): Int8Array {
        return this.buf!.slice(0, this.count);
    }

    // java.io.ByteArrayOutputStream.writeTo(Ljava/io/OutputStream;)V
    writeTo(output: OutputStream | null): void {
        if (output === null) {
            throw new NullPointerException();
        }
        output.write(this.buf, 0, this.count);
    }
}

// Copied by rs-lazarus from its std/src/java/util/zip/GZIPInputStream.ts into the RuneScape 2 (rev
// 245.2) client (built 2004-07-13), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InflateWasm } from '../../../natives/inflate';
import { ByteArrayInputStream } from '../../io/ByteArrayInputStream';
import { InputStream } from '../../io/InputStream';
import { IOException } from '../../io/IOException';
import { IndexOutOfBoundsException } from '../../lang/IndexOutOfBoundsException';
import { NullPointerException } from '../../lang/NullPointerException';

// java.util.zip.GZIPInputStream
// Synchronous RFC 1952 GZIP reader backed by InflateWasm.
export class GZIPInputStream extends InputStream {
    private readonly decoded: Int8Array;
    private pos = 0;

    // java.util.zip.GZIPInputStream.<init>(Ljava/io/InputStream;I)V
    constructor(input: InputStream | null, _size?: number) {
        super();
        if (input === null) {
            throw new NullPointerException();
        }
        if (!(input instanceof ByteArrayInputStream)) {
            throw new IOException('GZIPInputStream only supports ByteArrayInputStream');
        }
        const raw = input.readAllRemainingSync();
        this.decoded = decompressGzipSync(raw);
    }

    // java.util.zip.GZIPInputStream.read()I
    // java.util.zip.GZIPInputStream.read([B)I
    // java.util.zip.GZIPInputStream.read([BII)I
    override read(b?: Int8Array | null, off = 0, len?: number): number {
        if (b === undefined) {
            return this.readByteValue();
        }
        if (b === null) {
            throw new NullPointerException();
        }
        return this.readRange(b, off, len ?? b.length - (off | 0));
    }

    // java.util.zip.GZIPInputStream.read()I
    override readByteValue(): number {
        if (this.pos >= this.decoded.length) {
            return -1;
        }
        return this.decoded[this.pos++] & 0xff;
    }

    // java.util.zip.GZIPInputStream.read([BII)I
    override readRange(b: Int8Array | null, off: number, len: number): number {
        if (b === null) {
            throw new NullPointerException();
        }
        const start = off | 0;
        const requested = len | 0;
        if (start < 0 || requested < 0 || start > b.length - requested) {
            throw new IndexOutOfBoundsException();
        }
        if (requested === 0) {
            return 0;
        }
        if (this.pos >= this.decoded.length) {
            return -1;
        }
        const count = Math.min(requested, this.decoded.length - this.pos);
        for (let i = 0; i < count; i++) {
            b[start + i] = this.decoded[this.pos++];
        }
        return count;
    }

    // java.util.zip.GZIPInputStream.available()I
    override available(): number {
        return this.pos < this.decoded.length ? 1 : 0;
    }

    // java.util.zip.GZIPInputStream.close()V
    override close(): void {
    }
}

function decompressGzipSync(raw: Uint8Array): Int8Array {
    if (raw.length < 12 || raw[0] !== 0x1f || raw[1] !== 0x8b || raw[2] !== 0x08) {
        throw new IOException('Not in GZIP format');
    }
    const flags = raw[3];
    let pos = 10;
    if ((flags & 0x04) !== 0) {
        if (pos + 2 > raw.length) throw new IOException('Truncated GZIP FEXTRA');
        const xlen = raw[pos] | (raw[pos + 1] << 8);
        pos += 2 + xlen;
    }
    if ((flags & 0x08) !== 0) {
        while (pos < raw.length && raw[pos] !== 0) pos++;
        pos++;
    }
    if ((flags & 0x10) !== 0) {
        while (pos < raw.length && raw[pos] !== 0) pos++;
        pos++;
    }
    if ((flags & 0x02) !== 0) {
        pos += 2;
    }
    if (pos >= raw.length) {
        throw new IOException('Truncated GZIP stream');
    }
    const payloadLen = raw.length - pos;
    const maxCap = 32 * 1024 * 1024;
    const isizeHint =
        raw.length >= 18
            ? (raw[raw.length - 4] |
                  (raw[raw.length - 3] << 8) |
                  (raw[raw.length - 2] << 16) |
                  (raw[raw.length - 1] << 24)) >>>
              0
            : 0;
    const initialHint = isizeHint > 0 && isizeHint <= 4 * 1024 * 1024 ? isizeHint : 0;

    if (InflateWasm.isLoaded()) {
        let cap = Math.min(maxCap, Math.max(initialHint + 1, payloadLen * 8, 65536));
        while (cap <= maxCap) {
            const out = new Int8Array(cap);
            const written = InflateWasm.inflateRaw(raw, pos, payloadLen, out, 0, cap);
            if (written >= 0 && (written < cap || cap === maxCap)) {
                return out.subarray(0, written);
            }
            if (cap === maxCap) break;
            cap = Math.min(maxCap, cap * 2);
        }
        throw new IOException('Corrupt GZIP stream');
    }

    const bunGlobal = (globalThis as { Bun?: { gunzipSync(data: Uint8Array): Uint8Array } }).Bun;
    if (bunGlobal?.gunzipSync) {
        try {
            const out = bunGlobal.gunzipSync(raw);
            return new Int8Array(out.buffer, out.byteOffset, out.byteLength);
        } catch (err) {
            throw new IOException(err instanceof Error ? err.message : 'Corrupt GZIP stream');
        }
    }

    throw new IOException('InflateWasm is not loaded');
}

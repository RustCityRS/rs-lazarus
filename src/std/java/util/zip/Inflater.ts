// Copied by rs-lazarus from its std/src/java/util/zip/Inflater.ts into the Old School RuneScape
// (rev 178) client (built 2019-02-08), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../../jvm';
import { InflateWasm } from '../../../natives/inflate';
import { IOException } from '../../io/IOException';
import { DataFormatException } from './DataFormatException';

// java.util.zip.Inflater
// Backed by InflateWasm (js5-inflate.wasm) for both raw DEFLATE (nowrap = true) and zlib streams.
export class Inflater {
    private src: Uint8Array | null = null;
    private srcOff = 0;
    private srcLen = 0;
    private readonly nowrap: boolean;

    // java.util.zip.Inflater.<init>(Z)V
    constructor(nowrap: boolean = false) {
        this.nowrap = nowrap;
    }

    // java.util.zip.Inflater.setInput([BII)V
    setInput(b: Int8Array | null, off = 0, len?: number): void {
        const arr = requireNonNull(b);
        const start = off | 0;
        const count = (len ?? arr.length - start) | 0;
        this.src = new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength);
        this.srcOff = start;
        this.srcLen = Math.max(0, count);
    }

    // java.util.zip.Inflater.inflate([BII)I
    inflate(dst: Int8Array | null, off = 0, len?: number): number {
        const out = requireNonNull(dst);
        if (this.src === null || this.srcLen <= 0) {
            return 0;
        }
        const dstOff = off | 0;
        const dstLen = (len ?? out.length - dstOff) | 0;
        let inOff = this.srcOff;
        let inLen = this.srcLen;
        if (!this.nowrap && inLen >= 2) {
            inOff += 2;
            inLen -= 2;
        }
        if (InflateWasm.isLoaded()) {
            const written = InflateWasm.inflateRaw(this.src, inOff, inLen, out, dstOff, dstLen);
            if (written < 0) {
                throw new DataFormatException('corrupt DEFLATE stream');
            }
            this.srcLen = 0;
            return written | 0;
        }
        const bunGlobal = (globalThis as { Bun?: { inflateSync(data: Uint8Array): Uint8Array } }).Bun;
        if (bunGlobal?.inflateSync) {
            const slice = this.src.subarray(inOff, inOff + inLen);
            const inflated = bunGlobal.inflateSync(slice);
            const count = Math.min(dstLen, inflated.byteLength);
            for (let i = 0; i < count; i++) {
                out[dstOff + i] = (inflated[i] << 24) >> 24;
            }
            this.srcLen = 0;
            return count | 0;
        }
        throw new IOException('InflateWasm is not loaded');
    }

    // java.util.zip.Inflater.reset()V
    reset(): void {
        this.src = null;
        this.srcOff = 0;
        this.srcLen = 0;
    }

    // java.util.zip.Inflater.end()V
    end(): void {
        this.reset();
    }
}

// Copied by rs-lazarus from its std/src/natives/bzip2.ts into the Old School RuneScape (rev 109)
// client (built 2016-03-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { wasmBytes } from '../jvm/wasmAsset';

interface Bzip2WasmExports {
    memory: WebAssembly.Memory;
    staging(): number;
    decompress_stream(src: number, srcLen: number, dst: number, dstLen: number): number;
}

/**
 * Drop-in WASM libbzip2 1.0.8 block decoder (`js5-bzip.wasm`, 21 KB, zero imports)
 * for RuneScape's headerless BZip2 archives (revs 225–742).
 *
 * Works in private WASM scratch and copies into `dest` only on complete success,
 * returning `-1` on any error or when WASM isn't loaded so the decompiled pure-TS
 * BZip2 loop runs as an exact fallback.
 */
export class Bzip2Wasm {
    private static kernel: Bzip2WasmExports | null = null;
    private static memoryView: Uint8Array | null = null;

    static isLoaded(): boolean {
        return this.kernel !== null;
    }

    static async load(url = '/wasm/js5-bzip.wasm'): Promise<boolean> {
        if (this.kernel !== null) {
            return true;
        }
        if (typeof WebAssembly === 'undefined') {
            return false;
        }
        try {
            const bytes = await wasmBytes(url);
            if (bytes === null) {
                return false;
            }
            const mod = await WebAssembly.compile(bytes);
            this.installModule(mod);
            return true;
        } catch {
            return false;
        }
    }

    static installModule(module: WebAssembly.Module): void {
        this.kernel = new WebAssembly.Instance(module).exports as unknown as Bzip2WasmExports;
        this.memoryView = null;
    }

    /**
     * Signature matches RS2 `BZip2Decompressor.decompress(dest, destLen, src, srcLen, srcOff)`.
     * Returns decompressed byte count on success, or `-1` to fall back to the pure-TS loop.
     */
    static decompress(
        dest: Int8Array | Uint8Array | null,
        destLen: number,
        src: Int8Array | Uint8Array | null,
        srcLen: number,
        srcOff: number,
    ): number {
        const kernel = this.kernel;
        if (kernel === null || dest === null || src === null || srcOff < 0 || destLen < 0 || destLen > dest.length || src.buffer === dest.buffer) {
            return -1;
        }
        const availSrc = Math.min(srcLen | 0, src.length - srcOff);
        if (availSrc <= 0) {
            return -1;
        }

        const base = kernel.staging();
        const dstPtr = (base + ((availSrc + 7) & -8)) | 0;
        const required = (dstPtr + destLen) | 0;
        const memory = kernel.memory;
        if (required > memory.buffer.byteLength) {
            try {
                memory.grow(Math.ceil((required - memory.buffer.byteLength) / 65536));
            } catch {
                return -1;
            }
        }

        let view = this.memoryView;
        if (view === null || view.buffer !== memory.buffer) {
            view = new Uint8Array(memory.buffer);
            this.memoryView = view;
        }

        const srcBytes = new Uint8Array(src.buffer, src.byteOffset + srcOff, availSrc);
        view.set(srcBytes, base);

        const written = kernel.decompress_stream(base, availSrc, dstPtr, destLen);
        if (written < 0 || written > destLen) {
            return -1;
        }
        if (written > 0) {
            const dstBytes = new Uint8Array(dest.buffer, dest.byteOffset, written);
            dstBytes.set(view.subarray(dstPtr, dstPtr + written), 0);
        }
        return written;
    }
}

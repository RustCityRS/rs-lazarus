// Copied by rs-lazarus from its std/src/natives/inflate.ts into the Old School RuneScape (rev 131)
// client (built 2017-01-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { wasmBytes } from '../jvm/wasmAsset';

interface InflateWasmExports {
    memory: WebAssembly.Memory;
    init(): number;
    staging(): number;
    inflate_raw(src: number, srcLen: number, dst: number, dstLen: number): number;
    written(): number;
    reset(): void;
}

/**
 * Drop-in WASM raw DEFLATE inflater (`js5-inflate.wasm`, 17 KB, zero imports)
 * for `java.util.zip.Inflater` / `GZIPInputStream` (revs 530–742).
 */
export class InflateWasm {
    private static kernel: InflateWasmExports | null = null;
    private static memoryView: Uint8Array | null = null;

    static isLoaded(): boolean {
        return this.kernel !== null;
    }

    static async load(url = '/wasm/js5-inflate.wasm'): Promise<boolean> {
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
        const exports = new WebAssembly.Instance(module).exports as unknown as InflateWasmExports;
        exports.init();
        this.kernel = exports;
        this.memoryView = null;
    }

    static inflateRaw(
        src: Int8Array | Uint8Array,
        srcOff: number,
        srcLen: number,
        dst: Int8Array | Uint8Array,
        dstOff = 0,
        dstLen = dst.length - dstOff,
    ): number {
        const kernel = this.kernel;
        if (
            kernel === null ||
            srcOff < 0 ||
            srcLen <= 0 ||
            srcOff + srcLen > src.length ||
            dstOff < 0 ||
            dstLen < 0 ||
            dstOff + dstLen > dst.length
        ) {
            return -1;
        }

        const base = kernel.staging();
        const dstPtr = (base + ((srcLen + 7) & -8)) | 0;
        const required = (dstPtr + dstLen) | 0;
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

        const srcBytes = new Uint8Array(src.buffer, src.byteOffset + srcOff, srcLen);
        view.set(srcBytes, base);

        kernel.reset();
        const status = kernel.inflate_raw(base, srcLen, dstPtr, dstLen);
        if (status < 0) {
            return -1;
        }
        const n = kernel.written();
        if (n < 0 || n > dstLen) {
            return -1;
        }
        if (n > 0) {
            const dstBytes = new Uint8Array(dst.buffer, dst.byteOffset + dstOff, n);
            dstBytes.set(view.subarray(dstPtr, dstPtr + n), 0);
        }
        return n;
    }
}

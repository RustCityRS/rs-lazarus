// Copied by rs-lazarus from its std/src/natives/whirlpool.ts into the RuneScape 3 (rev 815) client
// (built 2014-07-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { wasmBytes } from '../jvm/wasmAsset';

interface WhirlpoolWasmExports {
    memory: WebAssembly.Memory;
    /** Resets the hash and returns the 16 KB input window. */
    begin(): number;
    /** Hashes the first `length` bytes of the input window. */
    update(length: number): void;
    /** Finishes the hash and returns its 64 bytes. */
    finish(): number;
}

const WINDOW = 16384;

/**
 * Drop-in WASM Whirlpool (`js5-whirlpool.wasm`, NESSIE's 3.0 reference code, zero imports) for
 * the client's one-shot digest of a byte range, which checks JS5 index and group hashes
 * (revs 647–742).
 *
 * `digest` returns `null` when WASM isn't loaded or the range is one the client's own code would
 * reject, so the decompiled BigInt Whirlpool runs as the exact fallback.
 */
export class WhirlpoolWasm {
    private static kernel: WhirlpoolWasmExports | null = null;

    static isLoaded(): boolean {
        return this.kernel !== null;
    }

    static async load(url = '/wasm/js5-whirlpool.wasm'): Promise<boolean> {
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
        this.kernel = new WebAssembly.Instance(module).exports as unknown as WhirlpoolWasmExports;
    }

    /**
     * The Whirlpool hash of `length` bytes of `bytes`, from `offset` when it is positive and from
     * the start otherwise (as the client's digest reads them).
     */
    static digest(bytes: Int8Array | null, offset: number, length: number): Int8Array | null {
        const kernel = this.kernel;
        if (kernel === null || bytes === null) {
            return null;
        }
        const start = offset > 0 ? offset : 0;
        // The client counts bits as `8 * length` in an int.
        if (length < 0 || length > 0x0fffffff || start > bytes.length - length) {
            return null;
        }
        const input = new Uint8Array(kernel.memory.buffer, kernel.begin(), WINDOW);
        const source = new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.length);
        let at = start;
        const end = start + length;
        while (at < end) {
            const n = Math.min(end - at, WINDOW);
            input.set(source.subarray(at, at + n));
            kernel.update(n);
            at += n;
        }
        const out = new Int8Array(64);
        out.set(new Int8Array(kernel.memory.buffer, kernel.finish(), 64));
        return out;
    }
}

// Copied by rs-lazarus from its std/src/jvm/kept-arrays.ts into the Old School RuneScape (rev 169)
// client (built 2018-04-20), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

/**
 * Primitive arrays a runtime object keeps from the client and reads or writes later:
 * DataBufferInt's data (a BufferedImage's raster) and MemoryImageSource's pixels.
 *
 * In the TypeScript build these are the client's own typed arrays, so the hooks stay null and
 * nothing happens. In the WasmGC build the client's array lives in the module, and the runtime
 * holds a JS copy made when the array crossed. The glue sets the hooks: `refresh` copies the
 * client's elements [from, to) into the copy before the runtime reads them, and `flush` copies
 * what the runtime wrote there back to the client's array.
 */
export const KeptArrays: {
    refresh: ((copy: ArrayBufferView, from: number, to: number) => void) | null;
    flush: ((copy: ArrayBufferView, from: number, to: number) => void) | null;
} = { refresh: null, flush: null };

/** Brings elements [from, to) of a kept array up to date before reading them. */
export function refreshKept(copy: ArrayBufferView | null, from = 0, to = -1): void {
    const refresh = KeptArrays.refresh;
    if (refresh !== null && copy !== null) refresh(copy, from, to);
}

/** Sends elements [from, to) of a kept array back after writing them. */
export function flushKept(copy: ArrayBufferView | null, from = 0, to = -1): void {
    const flush = KeptArrays.flush;
    if (flush !== null && copy !== null) flush(copy, from, to);
}

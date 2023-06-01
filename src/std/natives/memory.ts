// Copied by rs-lazarus from its std/src/natives/memory.ts into the Old School RuneScape (rev 214)
// client (built 2023-06-01), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Native memory: the address space the client's native libraries share, one WebAssembly.Memory.
//
// The client hands native addresses around as Java longs: jaclib heap buffers, mapped GL buffers
// and locked Direct3D buffers, which other natives then read or write (hw3d fills a mapped vertex
// buffer, glBufferDataARBa uploads from a heap buffer). As in a native process, an address is an
// offset into this memory, so a library compiled to WebAssembly that imports it (hw3d) reads and
// writes them in place, and its own malloc comes from the allocator here (csrc/native-memory).
//
// The first RESERVED bytes belong to that library's static data and stack. Blocks are 16-byte
// aligned, zeroed when handed out, and their space is reused once freed. Growing the memory
// replaces its ArrayBuffer, so a view (view, tail, blockAt) is only good until the next allocate.

/** The bytes below the first block: the static data and stack of the library that imports the memory. */
export const RESERVED = 1 << 20;
const ALIGN = 16;
const PAGE = 65536;
// The reserved area and 1 MiB of blocks: committed from the start, so no more than a client with
// little native memory needs (530 HD: direct buffers only); growth is by half again.
const INITIAL_PAGES = RESERVED / PAGE + 16; // 2 MiB
const MAXIMUM_PAGES = 65536; // 4 GiB, all of wasm32

const wasmMemory = new WebAssembly.Memory({ initial: INITIAL_PAGES, maximum: MAXIMUM_PAGES });

/** The memory a library compiled to WebAssembly imports as `env.memory`. */
export function nativeMemory(): WebAssembly.Memory {
    return wasmMemory;
}

// Blocks in use, ascending by base (parallel arrays), and the free ranges, ascending and coalesced.
const bases: number[] = [];
const sizes: number[] = [];
const blockViews = new Map<number, Uint8Array<ArrayBuffer>>();
let scalarMemory = new DataView(wasmMemory.buffer);
// A typed array's length becomes zero when WebAssembly replaces the backing buffer, even on a direct grow().
let scalarHeap = new Uint8Array(scalarMemory.buffer);
let scalarStart = 0;
let scalarEnd = 0;
const freeStarts: number[] = [];
const freeEnds: number[] = [];
let top = RESERVED;
let highWater = RESERVED;
let grown = 0;

/** How many times the memory has grown: a view taken before a change of this is stale. */
export function generation(): number {
    return grown;
}

/** The index of the block holding `address`, or -1. */
function find(address: number): number {
    let lo = 0;
    let hi = bases.length - 1;
    while (lo <= hi) {
        const mid = (lo + hi) >>> 1;
        if (address < bases[mid]) hi = mid - 1;
        else if (address >= bases[mid] + Math.max(sizes[mid], 1)) lo = mid + 1;
        else return mid;
    }
    return -1;
}

/** Where `base` goes in the ascending `list`. */
function insertionPoint(list: number[], base: number): number {
    let lo = 0;
    let hi = list.length;
    while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (list[mid] < base) lo = mid + 1;
        else hi = mid;
    }
    return lo;
}

function reserve(span: number): number {
    for (let i = 0; i < freeStarts.length; i++) {
        if (freeEnds[i] - freeStarts[i] < span) continue;
        const base = freeStarts[i];
        if (freeEnds[i] - base === span) {
            freeStarts.splice(i, 1);
            freeEnds.splice(i, 1);
        } else {
            freeStarts[i] = base + span;
        }
        new Uint8Array(wasmMemory.buffer, base, span).fill(0);
        return base;
    }
    const base = top;
    if (base + span > MAXIMUM_PAGES * PAGE) throw new RangeError(`native memory exhausted allocating ${span} bytes`);
    const have = wasmMemory.buffer.byteLength;
    if (base + span > have) {
        // At least half again, so growth (which replaces the ArrayBuffer) stays rare.
        const want = Math.max(base + span, Math.min(MAXIMUM_PAGES * PAGE, Math.floor(have * 1.5)));
        wasmMemory.grow(Math.ceil((want - have) / PAGE));
        blockViews.clear();
        grown++;
    }
    // Freeing the last block lowers top. Only its reused bytes need clearing, fresh pages start zeroed.
    if (base < highWater) new Uint8Array(wasmMemory.buffer, base, Math.min(span, highWater - base)).fill(0);
    top = base + span;
    if (top > highWater) highWater = top;
    return base;
}

/** Allocates `size` zeroed bytes and returns their address. */
export function allocate(size: number): bigint {
    const length = Math.max(0, size | 0);
    const span = Math.ceil(Math.max(length, 1) / ALIGN) * ALIGN;
    const base = reserve(span);
    const at = insertionPoint(bases, base);
    bases.splice(at, 0, base);
    sizes.splice(at, 0, length);
    return BigInt(base);
}

/** Frees the block at `address` (its start). Unknown addresses are ignored. */
export function free(address: bigint): void {
    const base = Number(address);
    const index = find(base);
    if (index < 0 || bases[index] !== base) return;
    blockViews.delete(base);
    if (base === scalarStart) scalarEnd = scalarStart = 0;
    const end = base + Math.ceil(Math.max(sizes[index], 1) / ALIGN) * ALIGN;
    bases.splice(index, 1);
    sizes.splice(index, 1);
    if (end === top) {
        top = base;
        // The free range just below now borders the top too.
        const last = freeStarts.length - 1;
        if (last >= 0 && freeEnds[last] === top) {
            top = freeStarts[last];
            freeStarts.pop();
            freeEnds.pop();
        }
        return;
    }
    let at = insertionPoint(freeStarts, base);
    freeStarts.splice(at, 0, base);
    freeEnds.splice(at, 0, end);
    if (at + 1 < freeStarts.length && freeEnds[at] === freeStarts[at + 1]) {
        freeEnds[at] = freeEnds[at + 1];
        freeStarts.splice(at + 1, 1);
        freeEnds.splice(at + 1, 1);
    }
    if (at > 0 && freeEnds[at - 1] === freeStarts[at]) {
        freeEnds[at - 1] = freeEnds[at];
        freeStarts.splice(at, 1);
        freeEnds.splice(at, 1);
        at--;
    }
}

/** The size of the block that starts at `address`, or -1. */
export function sizeAt(address: bigint): number {
    const base = Number(address);
    const index = find(base);
    return index >= 0 && bases[index] === base ? sizes[index] : -1;
}

/** The block that starts at `address`, or null. */
export function blockAt(address: bigint): Uint8Array<ArrayBuffer> | null {
    const size = sizeAt(address);
    return size < 0 ? null : new Uint8Array(wasmMemory.buffer as ArrayBuffer, Number(address), size);
}

/** The live allocation containing a jaggl client pointer. Pointers into one allocation share a view until memory grows. */
export function blockContaining(address: bigint): Uint8Array<ArrayBuffer> {
    const index = find(Number(address));
    if (index < 0) throw new RangeError(`native address 0x${address.toString(16)} is outside any allocation`);
    const base = bases[index];
    let block = blockViews.get(base);
    if (block === undefined) {
        block = new Uint8Array(wasmMemory.buffer as ArrayBuffer, base, sizes[index]);
        blockViews.set(base, block);
    }
    return block;
}

/** Whether [`address`, `address + length`) lies inside one block. */
export function owns(address: number, length: number): boolean {
    if (address >= scalarStart && address < scalarEnd && length >= 0 && length <= scalarEnd - address) return true;
    const index = find(address);
    return index >= 0 && length >= 0 && address - bases[index] + length <= sizes[index];
}

/** sun.misc.Unsafe scalar stores use absolute addresses and may be unaligned. Check the entire
 * write against its live allocation, reusing that allocation's bounds for consecutive stores. */
export function scalarView(address: number, bytes: 1 | 2 | 4): DataView {
    if (address >= scalarStart && address + bytes <= scalarEnd && scalarHeap.length !== 0) return scalarMemory;
    return locateScalarView(address, bytes);
}

/** Finds the live allocation for a sun.misc.Unsafe store and renews both heap views after a grow. */
function locateScalarView(address: number, bytes: 1 | 2 | 4): DataView {
    const index = find(address);
    if (index < 0 || address + bytes > bases[index] + sizes[index]) {
        throw new RangeError(`native access of ${bytes} bytes at 0x${address.toString(16)} is outside any allocation`);
    }
    scalarStart = bases[index];
    scalarEnd = scalarStart + sizes[index];
    if (scalarHeap.length === 0) {
        scalarMemory = new DataView(wasmMemory.buffer);
        scalarHeap = new Uint8Array(scalarMemory.buffer);
    }
    return scalarMemory;
}

/**
 * `length` bytes at `address`. Throws when they are not all inside one block: native code would
 * read or write memory it does not own.
 */
export function view(address: bigint, length: number): Uint8Array<ArrayBuffer> {
    const bytes = tryView(address, length);
    if (bytes === null) throw new RangeError(`native access of ${length} bytes at 0x${Number(address).toString(16)} is outside any allocation`);
    return bytes;
}

/** jagdx.IDirect3DDevice.Set{Vertex,Pixel}ShaderConstantF validates the full pointer range before borrowing its bytes. */
export function tryView(address: bigint, length: number): Uint8Array<ArrayBuffer> | null {
    const at = Number(address);
    return owns(at, length) ? new Uint8Array(wasmMemory.buffer as ArrayBuffer, at, length) : null;
}

/** The bytes from `address` to the end of its allocation. */
export function tail(address: bigint): Uint8Array<ArrayBuffer> {
    const at = Number(address);
    const index = find(at);
    if (index < 0) throw new RangeError(`native address 0x${at.toString(16)} is outside any allocation`);
    return new Uint8Array(wasmMemory.buffer as ArrayBuffer, at, bases[index] + sizes[index] - at);
}

/** Copies `length` bytes of `src` from `srcOffset` to `address + dstOffset`. */
export function write(address: bigint, dstOffset: number, src: Int8Array | Uint8Array, srcOffset: number, length: number): void {
    if (length <= 0) return;
    const bytes = new Uint8Array(src.buffer, src.byteOffset + srcOffset, length);
    view(address + BigInt(dstOffset), length).set(bytes);
}

/** Copies `length` bytes at `address + srcOffset` into `dst` from `dstOffset`. */
export function read(address: bigint, srcOffset: number, dst: Int8Array | Uint8Array, dstOffset: number, length: number): void {
    if (length <= 0) return;
    new Uint8Array(dst.buffer, dst.byteOffset + dstOffset, length).set(view(address + BigInt(srcOffset), length));
}

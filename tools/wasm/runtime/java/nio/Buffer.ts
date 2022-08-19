// java.nio.Buffer for the WasmGC build: std's (std/src/java/nio/Buffer.ts) compiled into the module
// in its place, with java.nio's ByteBuffer, ShortBuffer, IntBuffer and FloatBuffer (and std's
// CharBuffer, LongBuffer and DoubleBuffer, which hold their own arrays), so the client's buffer
// calls (ByteBuffer.putShort per vertex index, ~500k a second in-game) are no calls out.
//
// Compiled as client code at src/$wasm/java/nio/Buffer.ts, in place of std's: a call of one of
// std's methods becomes a call of the method here with the same name, or its name and a `$`
// suffix, that takes as many arguments (std's overloads are one method each here).
//
// Storage: a buffer's bytes are a heap byte array (`bytes`, element 0 at byte `base`), or native
// memory (`bytes` null, element 0 at address `base`: a direct buffer, what JNI addresses and
// Direct3D reads). A typed buffer made with allocate or wrap keeps its own typed array instead.

import { ObjectOps, type int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import BufferOverflowException from '../../../std/java/nio/BufferOverflowException';
import BufferUnderflowException from '../../../std/java/nio/BufferUnderflowException';
import InvalidMarkException from '../../../std/java/nio/InvalidMarkException';
import { alloc_native, bits_float, copy_array_i8, copy_native, float_bits, free_native, load_i16, load_i32, load_i8, store_i16, store_i32, store_i8 } from '../../$native';

/** A direct buffer's native memory, freed once no buffer viewing it is left. */
export class NativeBlock {
    private readonly $fin: { address: int } = ObjectOps.trackFinalizerStandIn(this, { address: 0 }, NativeBlock.prototype);
    get address(): int { return this.$fin.address; }
    set address(v: int) { this.$fin.address = v; }

    constructor(size: int) {
        this.address = size > 0 ? alloc_native(size) : 0;
    }

    finalize(): void {
        if (this.address !== 0) {
            free_native(this.address);
            this.address = 0;
        }
    }
}

/** What holds a buffer's elements: bytes, or a typed buffer's own array. */
export type StorageArray = Int8Array | Int16Array | Uint16Array | Int32Array | BigInt64Array | Float32Array | Float64Array;

export abstract class Buffer {
    protected markField: int = -1;
    protected positionField: int = 0;
    protected limitField: int = 0;
    protected readonly capacityField: int;
    /** The heap bytes, or null for native memory. */
    protected bytes: Int8Array | null = null;
    /** Element 0's byte offset in `bytes`, or its native address. */
    protected base: int = 0;
    /** Keeps a direct buffer's memory allocated while this views it. */
    protected block: NativeBlock | null = null;
    protected bigEndian: boolean = true;
    protected direct: boolean = false;

    protected constructor(mark: int, pos: int, lim: int, cap: int) {
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        this.capacityField = cap;
        this.limit$set(lim);
        this.position$set(pos);
        if (mark >= 0) {
            if (mark > pos) {
                throw new Error('IllegalArgumentException: mark > position: (' + mark + ' > ' + pos + ')');
            }
            this.markField = mark;
        }
    }

    // java.nio.Buffer.capacity()I
    capacity(): number {
        return this.capacityField;
    }

    // java.nio.Buffer.position()I
    position$get(): number {
        return this.positionField;
    }

    // java.nio.Buffer.position(I)Ljava/nio/Buffer;
    position$set(newPosition: number): Buffer {
        const p: int = newPosition | 0;
        if (p > this.limitField) {
            throw new Error('IllegalArgumentException: newPosition > limit: (' + p + ' > ' + this.limitField + ')');
        }
        if (p < 0) {
            throw new Error('IllegalArgumentException: newPosition < 0: (' + p + ' < 0)');
        }
        if (this.markField > p) {
            this.markField = -1;
        }
        this.positionField = p;
        return this;
    }

    // java.nio.Buffer.limit()I
    limit$get(): number {
        return this.limitField;
    }

    // java.nio.Buffer.limit(I)Ljava/nio/Buffer;
    limit$set(newLimit: number): Buffer {
        const l: int = newLimit | 0;
        if (l > this.capacityField) {
            throw new Error('IllegalArgumentException: newLimit > capacity: (' + l + ' > ' + this.capacityField + ')');
        }
        if (l < 0) {
            throw new Error('IllegalArgumentException: newLimit < 0: (' + l + ' < 0)');
        }
        this.limitField = l;
        if (this.positionField > l) {
            this.positionField = l;
        }
        if (this.markField > l) {
            this.markField = -1;
        }
        return this;
    }

    // java.nio.Buffer.mark()Ljava/nio/Buffer;
    mark(): Buffer {
        this.markField = this.positionField;
        return this;
    }

    // java.nio.Buffer.reset()Ljava/nio/Buffer;
    reset(): Buffer {
        const m: int = this.markField;
        if (m < 0) {
            throw new InvalidMarkException();
        }
        this.positionField = m;
        return this;
    }

    // java.nio.Buffer.clear()Ljava/nio/Buffer;
    clear(): Buffer {
        this.positionField = 0;
        this.limitField = this.capacityField;
        this.markField = -1;
        return this;
    }

    // java.nio.Buffer.flip()Ljava/nio/Buffer;
    flip(): Buffer {
        this.limitField = this.positionField;
        this.positionField = 0;
        this.markField = -1;
        return this;
    }

    // java.nio.Buffer.rewind()Ljava/nio/Buffer;
    rewind(): Buffer {
        this.positionField = 0;
        this.markField = -1;
        return this;
    }

    // java.nio.Buffer.remaining()I
    remaining(): number {
        const rem: int = (this.limitField - this.positionField) | 0;
        return rem > 0 ? rem : 0;
    }

    // java.nio.Buffer.hasRemaining()Z
    hasRemaining(): boolean {
        return this.positionField < this.limitField;
    }

    // java.nio.Buffer.isReadOnly()Z
    abstract isReadOnly(): boolean;

    // java.nio.Buffer.isDirect()Z
    isDirect(): boolean {
        return this.direct;
    }

    // java.nio.Buffer.markValue()I
    markValue(): number {
        return this.markField;
    }

    /** Makes this a view of a ByteBuffer's storage (asShortBuffer, asIntBuffer, asFloatBuffer). */
    viewOf(bytes: Int8Array | null, base: int, block: NativeBlock | null, bigEndian: boolean, direct: boolean): void {
        this.bytes = bytes;
        this.base = base;
        this.block = block;
        this.bigEndian = bigEndian;
        this.direct = direct;
    }

    /** JNI GetDirectBufferAddress: element 0's native address, 0 for a heap buffer. */
    directAddress(): int {
        return this.direct ? this.base : 0;
    }

    // A buffer handed to a runtime method that takes a java.nio buffer (JOGL's GL) crosses as a
    // std buffer standing in for it (glue.ts nioIn): over the same native memory, or over a copy
    // of a heap buffer's storage for the call. The glue reads the buffer through the `cross`
    // statics below, which dispatch here in the module (an exported method is called as itself).

    /** The kind of buffer: 0 byte, 1 short, 2 int, 3 float (std's BufferBytes.BufferKind), 4 char, 5 long, 6 double. */
    protected abstract storageKind(): int;

    /** The array holding the elements: the bytes (also under a view of a heap ByteBuffer), or a typed buffer's own array; null when they are in native memory. */
    protected storageArray(): StorageArray | null {
        return this.bytes;
    }

    /** Element 0: an index into storageArray() (counted in its elements), or a native address. */
    protected storageBase(): int {
        return this.base;
    }

    static crossKind(b: Buffer): int {
        return b.storageKind();
    }

    static crossArray(b: Buffer): StorageArray | null {
        return b.storageArray();
    }

    static crossBase(b: Buffer): int {
        return b.storageBase();
    }

    /** The byte order of the stored bytes (bytes and native memory; a typed buffer's own array holds numbers). */
    static crossBigEndian(b: Buffer): boolean {
        return b.bigEndian;
    }

    static crossCapacity(b: Buffer): int {
        return b.capacityField;
    }

    static crossReadOnly(b: Buffer): boolean {
        return b.isReadOnly();
    }

    static crossPosition(b: Buffer): int {
        return b.positionField;
    }

    static crossLimit(b: Buffer): int {
        return b.limitField;
    }

    /** What the runtime moved the position to (before crossPosition: setting the limit first keeps the position in range). */
    static crossSetPosition(b: Buffer, position: int): void {
        b.position$set(position);
    }

    static crossSetLimit(b: Buffer, limit: int): void {
        b.limit$set(limit);
    }

    /** The relative get index for `nb` bytes (or elements) and the position after them. */
    protected nextGetIndex(nb: int): int {
        const p: int = this.positionField;
        if (((this.limitField - p) | 0) < nb) {
            throw new BufferUnderflowException();
        }
        this.positionField = (p + nb) | 0;
        return p;
    }

    protected nextPutIndex(nb: int): int {
        const p: int = this.positionField;
        if (((this.limitField - p) | 0) < nb) {
            throw new BufferOverflowException();
        }
        this.positionField = (p + nb) | 0;
        return p;
    }

    /** An absolute index for `nb` units: in [0, limit - nb]. */
    protected checkIndex(i: int, nb: int): int {
        if (i < 0 || i > ((this.limitField - nb) | 0)) {
            throw new IndexOutOfBoundsException();
        }
        return i;
    }

    protected static checkRange(offset: int, length: int, size: int): void {
        if ((offset | length) < 0 || length > ((size - offset) | 0)) {
            throw new IndexOutOfBoundsException();
        }
    }

    protected discardMark(): void {
        this.markField = -1;
    }

    // Byte storage, `at` bytes past element 0, in this buffer's byte order.

    /** Copy before changing byte order, since even views with different orders can overlap. */
    protected copyBytes(at: int, src: Buffer, from: int, length: int, width: int): void {
        const dst = this.bytes;
        const a = src.bytes;
        const to: int = (this.base + at) | 0;
        const start: int = (src.base + from) | 0;
        if (dst !== null && a !== null) {
            copy_array_i8(dst, to, a, start, length);
        } else if (dst === null && a === null) {
            copy_native(to, start, length);
        } else {
            for (let i: int = 0; i < length; i = (i + 1) | 0) {
                this.writeI8((at + i) | 0, src.readI8((from + i) | 0));
            }
        }
        if (width === 1 || this.bigEndian === src.bigEndian) return;
        const end: int = (at + length) | 0;
        if (width === 2) {
            for (let i: int = at; i < end; i = (i + 2) | 0) {
                const v: int = this.readI16(i);
                this.writeI16(i, (v << 8) | ((v >> 8) & 0xff));
            }
        } else {
            for (let i: int = at; i < end; i = (i + 4) | 0) {
                this.writeI32(i, Buffer.swap32(this.readI32(i)));
            }
        }
    }

    protected readI8(at: int): int {
        const b = this.bytes;
        if (b !== null) {
            return b[(this.base + at) | 0];
        }
        return load_i8((this.base + at) | 0);
    }

    protected writeI8(at: int, value: int): void {
        const b = this.bytes;
        if (b !== null) {
            b[(this.base + at) | 0] = value;
            return;
        }
        store_i8((this.base + at) | 0, value);
    }

    protected readI16(at: int): int {
        const b = this.bytes;
        if (b !== null) {
            const i: int = (this.base + at) | 0;
            const hi: int = this.bigEndian ? b[i] : b[(i + 1) | 0];
            const lo: int = this.bigEndian ? b[(i + 1) | 0] : b[i];
            return ((hi << 24) >> 16) | (lo & 0xff);
        }
        const v: int = load_i16((this.base + at) | 0);
        return this.bigEndian ? (((v & 0xff) << 24) >> 16) | ((v >> 8) & 0xff) : v;
    }

    protected writeI16(at: int, value: int): void {
        const b = this.bytes;
        if (b !== null) {
            const i: int = (this.base + at) | 0;
            b[i] = this.bigEndian ? value >> 8 : value;
            b[(i + 1) | 0] = this.bigEndian ? value : value >> 8;
            return;
        }
        store_i16((this.base + at) | 0, this.bigEndian ? ((value & 0xff) << 8) | ((value >> 8) & 0xff) : value);
    }

    protected readI32(at: int): int {
        const b = this.bytes;
        if (b !== null) {
            const i: int = (this.base + at) | 0;
            if (this.bigEndian) {
                return (b[i] << 24) | ((b[(i + 1) | 0] & 0xff) << 16) | ((b[(i + 2) | 0] & 0xff) << 8) | (b[(i + 3) | 0] & 0xff);
            }
            return (b[(i + 3) | 0] << 24) | ((b[(i + 2) | 0] & 0xff) << 16) | ((b[(i + 1) | 0] & 0xff) << 8) | (b[i] & 0xff);
        }
        const v: int = load_i32((this.base + at) | 0);
        return this.bigEndian ? Buffer.swap32(v) : v;
    }

    protected writeI32(at: int, value: int): void {
        const b = this.bytes;
        if (b !== null) {
            const i: int = (this.base + at) | 0;
            if (this.bigEndian) {
                b[i] = value >> 24;
                b[(i + 1) | 0] = value >> 16;
                b[(i + 2) | 0] = value >> 8;
                b[(i + 3) | 0] = value;
            } else {
                b[i] = value;
                b[(i + 1) | 0] = value >> 8;
                b[(i + 2) | 0] = value >> 16;
                b[(i + 3) | 0] = value >> 24;
            }
            return;
        }
        store_i32((this.base + at) | 0, this.bigEndian ? Buffer.swap32(value) : value);
    }

    protected readF32(at: int): number {
        return bits_float(this.readI32(at));
    }

    protected writeF32(at: int, value: number): void {
        this.writeI32(at, float_bits(Math.fround(value)));
    }

    protected static swap32(v: int): int {
        return ((v & 0xff) << 24) | ((v & 0xff00) << 8) | ((v >>> 8) & 0xff00) | (v >>> 24);
    }
}

export default Buffer;

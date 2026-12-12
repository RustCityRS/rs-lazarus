// java.nio.ByteBuffer for the WasmGC build (see Buffer.ts here): std's
// (std/src/java/nio/ByteBuffer.ts) with the same behaviour, compiled into the module. A direct
// buffer's bytes are native memory from the start (std moves them there when JNI first asks for
// their address), so its address is good for natives at once.

import type { int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import BufferOverflowException from '../../../std/java/nio/BufferOverflowException';
import BufferUnderflowException from '../../../std/java/nio/BufferUnderflowException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { copy_array_i8 } from '../../$native';
import { Buffer, NativeBlock } from './Buffer';
import { FloatBuffer } from './FloatBuffer';
import { IntBuffer } from './IntBuffer';
import { ShortBuffer } from './ShortBuffer';

export class ByteBuffer extends Buffer {
    /** The array as wrapped or allocated (array(), arrayOffset()); null when direct. */
    private hb: Int8Array | null = null;
    private offset: int = 0;

    constructor(mark: int, pos: int, lim: int, cap: int) {
        super(mark, pos, lim, cap);
    }

    private static heap(array: Int8Array, mark: int, pos: int, lim: int, cap: int, offset: int): ByteBuffer {
        const buf = new ByteBuffer(mark, pos, lim, cap);
        buf.hb = array;
        buf.bytes = array;
        buf.base = offset;
        buf.offset = offset;
        return buf;
    }

    // java.nio.ByteBuffer.allocateDirect(I)Ljava/nio/ByteBuffer;
    static allocateDirect(capacity: number): ByteBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        const buf = new ByteBuffer(-1, 0, cap, cap);
        const block = new NativeBlock(cap);
        buf.block = block;
        buf.base = block.address;
        buf.direct = true;
        return buf;
    }

    // java.nio.ByteBuffer.allocate(I)Ljava/nio/ByteBuffer;
    static allocate(capacity: number): ByteBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        return ByteBuffer.heap(new Int8Array(cap), -1, 0, cap, cap, 0);
    }

    // java.nio.ByteBuffer.wrap([B)Ljava/nio/ByteBuffer;
    static wrap$whole(array: Int8Array | null): ByteBuffer {
        const a = array!;
        return ByteBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.ByteBuffer.wrap([BII)Ljava/nio/ByteBuffer;
    static wrap$range(array: Int8Array | null, offset: number, length: number): ByteBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        return ByteBuffer.heap(a, -1, off, lim, a.length, 0);
    }

    // java.nio.ByteBuffer.slice()Ljava/nio/ByteBuffer;
    slice(): ByteBuffer {
        const pos: int = this.positionField;
        const size: int = this.limitField > pos ? (this.limitField - pos) | 0 : 0;
        const buf = new ByteBuffer(-1, 0, size, size);
        buf.hb = this.hb;
        buf.bytes = this.bytes;
        buf.block = this.block;
        buf.direct = this.direct;
        buf.base = (this.base + pos) | 0;
        buf.offset = (this.offset + pos) | 0;
        return buf;
    }

    // java.nio.ByteBuffer.get()B (the relative single-byte get)
    getByte(): number {
        return this.readI8(this.nextGetIndex(1));
    }

    // java.nio.ByteBuffer.get()B
    get$next(): number {
        return this.readI8(this.nextGetIndex(1));
    }

    // java.nio.ByteBuffer.get(I)B
    get$at(index: number): number {
        return this.readI8(this.checkIndex(index | 0, 1));
    }

    // java.nio.ByteBuffer.get([B)Ljava/nio/ByteBuffer;
    get$array(dst: Int8Array | null): ByteBuffer {
        const d = dst!;
        return this.get$range(d, 0, d.length);
    }

    // java.nio.ByteBuffer.get([BII)Ljava/nio/ByteBuffer;
    get$range(dst: Int8Array | null, offset: number, length: number): ByteBuffer {
        const d = dst!;
        const off: int = offset | 0;
        const len: int = length | 0;
        Buffer.checkRange(off, len, d.length);
        const pos: int = this.positionField;
        if (len > ((this.limitField - pos) | 0)) {
            throw new BufferUnderflowException();
        }
        const a = this.bytes;
        if (a !== null) {
            copy_array_i8(d, off, a, (this.base + pos) | 0, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                d[(off + i) | 0] = this.readI8((pos + i) | 0);
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.ByteBuffer.put(B)Ljava/nio/ByteBuffer; (the relative single-byte put)
    putByte(value: number): ByteBuffer {
        this.writeI8(this.nextPutIndex(1), value | 0);
        return this;
    }

    // java.nio.ByteBuffer.put(B)Ljava/nio/ByteBuffer;
    put$byte(b: number): ByteBuffer {
        this.writeI8(this.nextPutIndex(1), b | 0);
        return this;
    }

    // java.nio.ByteBuffer.put(IB)Ljava/nio/ByteBuffer;
    put$at(index: number, b: number): ByteBuffer {
        this.writeI8(this.checkIndex(index | 0, 1), b | 0);
        return this;
    }

    // java.nio.ByteBuffer.put([B)Ljava/nio/ByteBuffer;
    put$array(src: Int8Array | null): ByteBuffer {
        const s = src!;
        return this.put$range(s, 0, s.length);
    }

    // java.nio.ByteBuffer.put([BII)Ljava/nio/ByteBuffer;
    put$range(src: Int8Array | null, offset: number, length: number): ByteBuffer {
        const s = src!;
        const off: int = offset | 0;
        const len: int = length | 0;
        Buffer.checkRange(off, len, s.length);
        const pos: int = this.positionField;
        if (len > ((this.limitField - pos) | 0)) {
            throw new BufferOverflowException();
        }
        const a = this.bytes;
        if (a !== null) {
            copy_array_i8(a, (this.base + pos) | 0, s, off, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                this.writeI8((pos + i) | 0, s[(off + i) | 0]);
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.ByteBuffer.put(Ljava/nio/ByteBuffer;)Ljava/nio/ByteBuffer;
    put$buffer(src: ByteBuffer): ByteBuffer {
        if (src === this) {
            throw new Error('IllegalArgumentException: The source buffer is this buffer');
        }
        const srcPos: int = src.positionField;
        const srcRem: int = srcPos <= src.limitField ? (src.limitField - srcPos) | 0 : 0;
        const pos: int = this.positionField;
        const rem: int = pos <= this.limitField ? (this.limitField - pos) | 0 : 0;
        if (srcRem > rem) {
            throw new BufferOverflowException();
        }
        this.copyBytes(pos, src, srcPos, srcRem, 1);
        this.positionField = (pos + srcRem) | 0;
        src.positionField = (srcPos + srcRem) | 0;
        return this;
    }

    // java.nio.ByteBuffer.getShort()S
    getShort$next(): number {
        return this.readI16(this.nextGetIndex(2));
    }

    // java.nio.ByteBuffer.getShort(I)S
    getShort$at(index: number): number {
        return this.readI16(this.checkIndex(index | 0, 2));
    }

    // java.nio.ByteBuffer.putShort(S)Ljava/nio/ByteBuffer;
    putShort$next(value: number): ByteBuffer {
        this.writeI16(this.nextPutIndex(2), value | 0);
        return this;
    }

    // java.nio.ByteBuffer.putShort(IS)Ljava/nio/ByteBuffer;
    putShort$at(index: number, value: number): ByteBuffer {
        this.writeI16(this.checkIndex(index | 0, 2), value | 0);
        return this;
    }

    // java.nio.ByteBuffer.getInt()I
    getInt$next(): number {
        return this.readI32(this.nextGetIndex(4));
    }

    // java.nio.ByteBuffer.getInt(I)I
    getInt$at(index: number): number {
        return this.readI32(this.checkIndex(index | 0, 4));
    }

    // java.nio.ByteBuffer.putInt(I)Ljava/nio/ByteBuffer;
    putInt$next(value: number): ByteBuffer {
        this.writeI32(this.nextPutIndex(4), value | 0);
        return this;
    }

    // java.nio.ByteBuffer.putInt(II)Ljava/nio/ByteBuffer;
    putInt$at(index: number, value: number): ByteBuffer {
        this.writeI32(this.checkIndex(index | 0, 4), value | 0);
        return this;
    }

    // java.nio.ByteBuffer.getFloat()F
    getFloat$next(): number {
        return this.readF32(this.nextGetIndex(4));
    }

    // java.nio.ByteBuffer.getFloat(I)F
    getFloat$at(index: number): number {
        return this.readF32(this.checkIndex(index | 0, 4));
    }

    // java.nio.ByteBuffer.putFloat(F)Ljava/nio/ByteBuffer;
    putFloat$next(value: number): ByteBuffer {
        this.writeF32(this.nextPutIndex(4), value);
        return this;
    }

    // java.nio.ByteBuffer.putFloat(IF)Ljava/nio/ByteBuffer;
    putFloat$at(index: number, value: number): ByteBuffer {
        this.writeF32(this.checkIndex(index | 0, 4), value);
        return this;
    }

    // java.nio.ByteBuffer.asShortBuffer()Ljava/nio/ShortBuffer;
    asShortBuffer(): ShortBuffer {
        const pos: int = this.positionField;
        const size: int = ((this.limitField - pos) | 0) >> 1;
        const view = new ShortBuffer(-1, 0, size, size);
        view.viewOf(this.bytes, (this.base + pos) | 0, this.block, this.bigEndian, this.direct);
        return view;
    }

    // java.nio.ByteBuffer.asIntBuffer()Ljava/nio/IntBuffer;
    asIntBuffer(): IntBuffer {
        const pos: int = this.positionField;
        const size: int = ((this.limitField - pos) | 0) >> 2;
        const view = new IntBuffer(-1, 0, size, size);
        view.viewOf(this.bytes, (this.base + pos) | 0, this.block, this.bigEndian, this.direct);
        return view;
    }

    // java.nio.ByteBuffer.asFloatBuffer()Ljava/nio/FloatBuffer;
    asFloatBuffer(): FloatBuffer {
        const pos: int = this.positionField;
        const size: int = ((this.limitField - pos) | 0) >> 2;
        const view = new FloatBuffer(-1, 0, size, size);
        view.viewOf(this.bytes, (this.base + pos) | 0, this.block, this.bigEndian, this.direct);
        return view;
    }

    // java.nio.ByteBuffer.order()Ljava/nio/ByteOrder;
    order$get(): ByteOrder {
        return this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    // java.nio.ByteBuffer.order(Ljava/nio/ByteOrder;)Ljava/nio/ByteBuffer; (null: LITTLE_ENDIAN, as in Java)
    order$set(bo: ByteOrder | null): ByteBuffer {
        this.bigEndian = bo === ByteOrder.BIG_ENDIAN;
        return this;
    }

    protected storageKind(): int {
        return 0;
    }

    // java.nio.ByteBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.ByteBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.ByteBuffer.array()[B
    array(): Int8Array {
        const a = this.hb;
        if (a === null) {
            throw new Error('UnsupportedOperationException');
        }
        return a;
    }

    // java.nio.ByteBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw new Error('UnsupportedOperationException');
        }
        return this.offset;
    }
}

export default ByteBuffer;

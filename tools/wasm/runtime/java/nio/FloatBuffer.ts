// java.nio.FloatBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own float[] (allocate, wrap), or a ByteBuffer's bytes (asFloatBuffer: how the
// Direct3D toolkit fills shader constants, once per draw).

import type { int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import BufferOverflowException from '../../../std/java/nio/BufferOverflowException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import ReadOnlyBufferException from '../../../std/java/nio/ReadOnlyBufferException';
import { bits_float, copy_array_f32, float_bits } from '../../$native';
import { Buffer } from './Buffer';

export class FloatBuffer extends Buffer {
    private hb: Float32Array | null = null;
    private offset: int = 0;
    private readOnly: boolean = false;

    constructor(mark: int, pos: int, lim: int, cap: int) {
        super(mark, pos, lim, cap);
    }

    // java.nio.FloatBuffer.allocate(I)Ljava/nio/FloatBuffer;
    static allocate(capacity: number): FloatBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        const buf = new FloatBuffer(-1, 0, cap, cap);
        buf.hb = new Float32Array(cap);
        return buf;
    }

    // java.nio.FloatBuffer.wrap([F)Ljava/nio/FloatBuffer;
    static wrap$whole(array: Float32Array | null): FloatBuffer {
        const a = array!;
        return FloatBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.FloatBuffer.wrap([FII)Ljava/nio/FloatBuffer;
    static wrap$range(array: Float32Array | null, offset: number, length: number): FloatBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        const buf = new FloatBuffer(-1, off, lim, a.length);
        buf.hb = a;
        return buf;
    }

    // java.nio.FloatBuffer.asReadOnlyBuffer()Ljava/nio/FloatBuffer;
    asReadOnlyBuffer(): FloatBuffer {
        const buf = new FloatBuffer(this.markField, this.positionField, this.limitField, this.capacityField);
        buf.hb = this.hb;
        buf.offset = this.offset;
        buf.viewOf(this.bytes, this.base, this.block, this.bigEndian, this.direct);
        buf.readOnly = true;
        return buf;
    }

    private at(i: int): number {
        const a = this.hb;
        if (a !== null) {
            return a[(this.offset + i) | 0];
        }
        return this.readF32(i << 2);
    }

    private set(i: int, v: number): void {
        const a = this.hb;
        if (a !== null) {
            a[(this.offset + i) | 0] = v;
            return;
        }
        this.writeF32(i << 2, v);
    }

    // java.nio.FloatBuffer.get()F
    get$next(): number {
        return this.at(this.nextGetIndex(1));
    }

    // java.nio.FloatBuffer.get(I)F
    get$at(index: number): number {
        return this.at(this.checkIndex(index | 0, 1));
    }

    // java.nio.FloatBuffer.put(F)Ljava/nio/FloatBuffer;
    put$value(value: number): FloatBuffer {
        if (this.readOnly) throw new ReadOnlyBufferException();
        this.set(this.nextPutIndex(1), value);
        return this;
    }

    // java.nio.FloatBuffer.put(IF)Ljava/nio/FloatBuffer;
    put$at(index: number, value: number): FloatBuffer {
        if (this.readOnly) throw new ReadOnlyBufferException();
        this.set(this.checkIndex(index | 0, 1), value);
        return this;
    }

    // java.nio.FloatBuffer.put([F)Ljava/nio/FloatBuffer;
    put$array(src: Float32Array | null): FloatBuffer {
        const s = src!;
        return this.put$range(s, 0, s.length);
    }

    // java.nio.FloatBuffer.put([FII)Ljava/nio/FloatBuffer;
    put$range(src: Float32Array | null, offset: number, length: number): FloatBuffer {
        if (this.readOnly) throw new ReadOnlyBufferException();
        const s = src!;
        const off: int = offset | 0;
        const len: int = length | 0;
        Buffer.checkRange(off, len, s.length);
        const pos: int = this.positionField;
        if (len > ((this.limitField - pos) | 0)) {
            throw new BufferOverflowException();
        }
        const a = this.hb;
        if (a !== null) {
            copy_array_f32(a, (this.offset + pos) | 0, s, off, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                this.writeI32((pos + i) << 2, float_bits(s[(off + i) | 0]));
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.FloatBuffer.put(Ljava/nio/FloatBuffer;)Ljava/nio/FloatBuffer;
    put$buffer(src: FloatBuffer): FloatBuffer {
        if (this.readOnly && this.hb !== null) throw new ReadOnlyBufferException();
        if (src === this) {
            throw new Error('IllegalArgumentException: The source buffer is this buffer');
        }
        if (this.readOnly) throw new ReadOnlyBufferException();
        const srcPos: int = src.positionField;
        const n: int = srcPos <= src.limitField ? (src.limitField - srcPos) | 0 : 0;
        const pos: int = this.positionField;
        if (n > ((this.limitField - pos) | 0)) {
            throw new BufferOverflowException();
        }
        const dst = this.hb;
        const a = src.hb;
        if (dst !== null && a !== null) {
            copy_array_f32(dst, (this.offset + pos) | 0, a, (src.offset + srcPos) | 0, n);
        } else if (dst === null && a === null) {
            this.copyBytes(pos << 2, src, srcPos << 2, n << 2, 4);
        } else if (dst !== null) {
            for (let i: int = 0; i < n; i = (i + 1) | 0) {
                dst[(this.offset + pos + i) | 0] = bits_float(src.readI32((srcPos + i) << 2));
            }
        } else {
            for (let i: int = 0; i < n; i = (i + 1) | 0) {
                this.writeI32((pos + i) << 2, float_bits(a![(src.offset + srcPos + i) | 0]));
            }
        }
        this.positionField = (pos + n) | 0;
        src.positionField = (srcPos + n) | 0;
        return this;
    }

    // java.nio.FloatBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.hb === null && this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    protected storageKind(): int {
        return 3;
    }

    protected override storageArray(): Int8Array | Int16Array | Int32Array | Float32Array | null {
        return this.hb !== null ? this.hb : this.bytes;
    }

    protected override storageBase(): int {
        return this.hb !== null ? this.offset : this.base;
    }

    // java.nio.FloatBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return this.readOnly;
    }

    // java.nio.FloatBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null && !this.readOnly;
    }

    // java.nio.FloatBuffer.array()[F
    array(): Float32Array {
        const a = this.hb;
        if (a === null) {
            throw new Error('UnsupportedOperationException');
        }
        return a;
    }

    // java.nio.FloatBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw new Error('UnsupportedOperationException');
        }
        return this.offset;
    }
}

export default FloatBuffer;

// java.nio.IntBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own int[] (allocate, wrap), or a ByteBuffer's bytes (asIntBuffer).

import type { int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import BufferOverflowException from '../../../std/java/nio/BufferOverflowException';
import BufferUnderflowException from '../../../std/java/nio/BufferUnderflowException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { copy_array_i32 } from '../../$native';
import { Buffer } from './Buffer';

export class IntBuffer extends Buffer {
    private hb: Int32Array | null = null;
    private offset: int = 0;

    constructor(mark: int, pos: int, lim: int, cap: int) {
        super(mark, pos, lim, cap);
    }

    // java.nio.IntBuffer.allocate(I)Ljava/nio/IntBuffer;
    static allocate(capacity: number): IntBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        const buf = new IntBuffer(-1, 0, cap, cap);
        buf.hb = new Int32Array(cap);
        return buf;
    }

    // java.nio.IntBuffer.wrap([I)Ljava/nio/IntBuffer;
    static wrap$whole(array: Int32Array | null): IntBuffer {
        const a = array!;
        return IntBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.IntBuffer.wrap([III)Ljava/nio/IntBuffer;
    static wrap$range(array: Int32Array | null, offset: number, length: number): IntBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        const buf = new IntBuffer(-1, off, lim, a.length);
        buf.hb = a;
        return buf;
    }

    private at(i: int): int {
        const a = this.hb;
        if (a !== null) {
            return a[(this.offset + i) | 0];
        }
        return this.readI32(i << 2);
    }

    private set(i: int, v: int): void {
        const a = this.hb;
        if (a !== null) {
            a[(this.offset + i) | 0] = v;
            return;
        }
        this.writeI32(i << 2, v);
    }

    // java.nio.IntBuffer.get()I
    get$next(): number {
        return this.at(this.nextGetIndex(1));
    }

    // java.nio.IntBuffer.get(I)I
    get$at(index: number): number {
        return this.at(this.checkIndex(index | 0, 1));
    }

    // java.nio.IntBuffer.get([I)Ljava/nio/IntBuffer;
    get$array(dst: Int32Array | null): IntBuffer {
        const d = dst!;
        return this.get$range(d, 0, d.length);
    }

    // java.nio.IntBuffer.get([III)Ljava/nio/IntBuffer;
    get$range(dst: Int32Array | null, offset: number, length: number): IntBuffer {
        const d = dst!;
        const off: int = offset | 0;
        const len: int = length | 0;
        Buffer.checkRange(off, len, d.length);
        const pos: int = this.positionField;
        if (len > ((this.limitField - pos) | 0)) {
            throw new BufferUnderflowException();
        }
        const a = this.hb;
        if (a !== null) {
            copy_array_i32(d, off, a, (this.offset + pos) | 0, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                d[(off + i) | 0] = this.readI32((pos + i) << 2);
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.IntBuffer.put(I)Ljava/nio/IntBuffer;
    put$value(value: number): IntBuffer {
        this.set(this.nextPutIndex(1), value | 0);
        return this;
    }

    // java.nio.IntBuffer.put(II)Ljava/nio/IntBuffer;
    put$at(index: number, value: number): IntBuffer {
        this.set(this.checkIndex(index | 0, 1), value | 0);
        return this;
    }

    // java.nio.IntBuffer.put([I)Ljava/nio/IntBuffer;
    put$array(src: Int32Array | null): IntBuffer {
        const s = src!;
        return this.put$range(s, 0, s.length);
    }

    // java.nio.IntBuffer.put([III)Ljava/nio/IntBuffer;
    put$range(src: Int32Array | null, offset: number, length: number): IntBuffer {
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
            copy_array_i32(a, (this.offset + pos) | 0, s, off, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                this.writeI32((pos + i) << 2, s[(off + i) | 0]);
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.IntBuffer.put(Ljava/nio/IntBuffer;)Ljava/nio/IntBuffer;
    put$buffer(src: IntBuffer): IntBuffer {
        if (src === this) {
            throw new Error('IllegalArgumentException: The source buffer is this buffer');
        }
        const srcPos: int = src.positionField;
        const n: int = srcPos <= src.limitField ? (src.limitField - srcPos) | 0 : 0;
        const pos: int = this.positionField;
        if (n > ((this.limitField - pos) | 0)) {
            throw new BufferOverflowException();
        }
        const dst = this.hb;
        const a = src.hb;
        if (dst !== null && a !== null) {
            copy_array_i32(dst, (this.offset + pos) | 0, a, (src.offset + srcPos) | 0, n);
        } else if (dst === null && a === null) {
            this.copyBytes(pos << 2, src, srcPos << 2, n << 2, 4);
        } else {
            for (let i: int = 0; i < n; i = (i + 1) | 0) {
                this.set((pos + i) | 0, src.at((srcPos + i) | 0));
            }
        }
        this.positionField = (pos + n) | 0;
        src.positionField = (srcPos + n) | 0;
        return this;
    }

    // java.nio.IntBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.hb === null && this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    protected storageKind(): int {
        return 2;
    }

    protected override storageArray(): Int8Array | Int16Array | Int32Array | Float32Array | null {
        return this.hb !== null ? this.hb : this.bytes;
    }

    protected override storageBase(): int {
        return this.hb !== null ? this.offset : this.base;
    }

    // java.nio.IntBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.IntBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.IntBuffer.array()[I
    array(): Int32Array {
        const a = this.hb;
        if (a === null) {
            throw new Error('UnsupportedOperationException');
        }
        return a;
    }

    // java.nio.IntBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw new Error('UnsupportedOperationException');
        }
        return this.offset;
    }
}

export default IntBuffer;

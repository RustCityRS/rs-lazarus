// java.nio.ShortBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own short[] (allocate, wrap), or a ByteBuffer's bytes (asShortBuffer).

import type { int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import BufferOverflowException from '../../../std/java/nio/BufferOverflowException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { copy_array_i16 } from '../../$native';
import { Buffer } from './Buffer';

export class ShortBuffer extends Buffer {
    private hb: Int16Array | null = null;
    private offset: int = 0;

    constructor(mark: int, pos: int, lim: int, cap: int) {
        super(mark, pos, lim, cap);
    }

    // java.nio.ShortBuffer.allocate(I)Ljava/nio/ShortBuffer;
    static allocate(capacity: number): ShortBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        const buf = new ShortBuffer(-1, 0, cap, cap);
        buf.hb = new Int16Array(cap);
        return buf;
    }

    // java.nio.ShortBuffer.wrap([S)Ljava/nio/ShortBuffer;
    static wrap$whole(array: Int16Array | null): ShortBuffer {
        const a = array!;
        return ShortBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.ShortBuffer.wrap([SII)Ljava/nio/ShortBuffer;
    static wrap$range(array: Int16Array | null, offset: number, length: number): ShortBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        const buf = new ShortBuffer(-1, off, lim, a.length);
        buf.hb = a;
        return buf;
    }

    private at(i: int): int {
        const a = this.hb;
        if (a !== null) {
            return a[(this.offset + i) | 0];
        }
        return this.readI16(i << 1);
    }

    private set(i: int, v: int): void {
        const a = this.hb;
        if (a !== null) {
            a[(this.offset + i) | 0] = v;
            return;
        }
        this.writeI16(i << 1, v);
    }

    // java.nio.ShortBuffer.get()S
    get$next(): number {
        return this.at(this.nextGetIndex(1));
    }

    // java.nio.ShortBuffer.get(I)S
    get$at(index: number): number {
        return this.at(this.checkIndex(index | 0, 1));
    }

    // java.nio.ShortBuffer.put(S)Ljava/nio/ShortBuffer;
    put$value(value: number): ShortBuffer {
        this.set(this.nextPutIndex(1), value | 0);
        return this;
    }

    // java.nio.ShortBuffer.put(IS)Ljava/nio/ShortBuffer;
    put$at(index: number, value: number): ShortBuffer {
        this.set(this.checkIndex(index | 0, 1), value | 0);
        return this;
    }

    // java.nio.ShortBuffer.put([S)Ljava/nio/ShortBuffer;
    put$array(src: Int16Array | null): ShortBuffer {
        const s = src!;
        return this.put$range(s, 0, s.length);
    }

    // java.nio.ShortBuffer.put([SII)Ljava/nio/ShortBuffer;
    put$range(src: Int16Array | null, offset: number, length: number): ShortBuffer {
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
            copy_array_i16(a, (this.offset + pos) | 0, s, off, len);
        } else {
            for (let i: int = 0; i < len; i = (i + 1) | 0) {
                this.writeI16((pos + i) << 1, s[(off + i) | 0]);
            }
        }
        this.positionField = (pos + len) | 0;
        return this;
    }

    // java.nio.ShortBuffer.put(Ljava/nio/ShortBuffer;)Ljava/nio/ShortBuffer;
    put$buffer(src: ShortBuffer): ShortBuffer {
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
            copy_array_i16(dst, (this.offset + pos) | 0, a, (src.offset + srcPos) | 0, n);
        } else if (dst === null && a === null) {
            this.copyBytes(pos << 1, src, srcPos << 1, n << 1, 2);
        } else {
            for (let i: int = 0; i < n; i = (i + 1) | 0) {
                this.set((pos + i) | 0, src.at((srcPos + i) | 0));
            }
        }
        this.positionField = (pos + n) | 0;
        src.positionField = (srcPos + n) | 0;
        return this;
    }

    // java.nio.ShortBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.hb === null && this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    protected storageKind(): int {
        return 1;
    }

    protected override storageArray(): Int8Array | Int16Array | Int32Array | Float32Array | null {
        return this.hb !== null ? this.hb : this.bytes;
    }

    protected override storageBase(): int {
        return this.hb !== null ? this.offset : this.base;
    }

    // java.nio.ShortBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.ShortBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.ShortBuffer.array()[S
    array(): Int16Array {
        const a = this.hb;
        if (a === null) {
            throw new Error('UnsupportedOperationException');
        }
        return a;
    }

    // java.nio.ShortBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw new Error('UnsupportedOperationException');
        }
        return this.offset;
    }
}

export default ShortBuffer;

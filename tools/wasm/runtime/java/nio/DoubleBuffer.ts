// java.nio.DoubleBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own double[] (allocate, wrap), as std's (which has no ByteBuffer view of doubles).
// A client may name the class without making one (jaggl's opengl, 555-578, tests each Buffer it
// is given against every java.nio buffer class), which the module's java.nio has to answer.

import type { double, int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { Buffer } from './Buffer';

export class DoubleBuffer extends Buffer {
    private readonly hb: Float64Array;

    constructor(mark: int, pos: int, lim: int, cap: int, hb: Float64Array) {
        super(mark, pos, lim, cap);
        this.hb = hb;
    }

    // java.nio.DoubleBuffer.allocate(I)Ljava/nio/DoubleBuffer;
    static allocate(capacity: number): DoubleBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        return new DoubleBuffer(-1, 0, cap, cap, new Float64Array(cap));
    }

    // java.nio.DoubleBuffer.wrap([D)Ljava/nio/DoubleBuffer;
    static wrap$whole(array: Float64Array | null): DoubleBuffer {
        const a = array!;
        return DoubleBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.DoubleBuffer.wrap([DII)Ljava/nio/DoubleBuffer;
    static wrap$range(array: Float64Array | null, offset: number, length: number): DoubleBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        return new DoubleBuffer(-1, off, lim, a.length, a);
    }

    // java.nio.DoubleBuffer.get()D
    get$next(): double {
        return this.hb[this.nextGetIndex(1)];
    }

    // java.nio.DoubleBuffer.get(I)D
    get$at(index: number): double {
        return this.hb[this.checkIndex(index | 0, 1)];
    }

    // java.nio.DoubleBuffer.put(D)Ljava/nio/DoubleBuffer;
    put$value(value: double): DoubleBuffer {
        this.hb[this.nextPutIndex(1)] = value;
        return this;
    }

    // java.nio.DoubleBuffer.put(ID)Ljava/nio/DoubleBuffer;
    put$at(index: number, value: double): DoubleBuffer {
        this.hb[this.checkIndex(index | 0, 1)] = value;
        return this;
    }

    // java.nio.DoubleBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        // a heap buffer's, as std's
        return ByteOrder.nativeOrder();
    }

    protected storageKind(): int {
        return 6;
    }

    protected override storageArray(): Float64Array {
        return this.hb;
    }

    protected override storageBase(): int {
        return 0;
    }

    // java.nio.DoubleBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.DoubleBuffer.hasArray()Z
    hasArray(): boolean {
        return true;
    }

    // java.nio.DoubleBuffer.array()[D
    array(): Float64Array {
        return this.hb;
    }

    // java.nio.DoubleBuffer.arrayOffset()I
    arrayOffset(): number {
        return 0;
    }
}

export default DoubleBuffer;

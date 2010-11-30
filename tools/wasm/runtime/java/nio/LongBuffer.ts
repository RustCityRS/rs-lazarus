// java.nio.LongBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own long[] (allocate, wrap), as std's (which has no ByteBuffer view of longs).
// A client may name the class without making one (jaggl's opengl, 555-578, tests each Buffer it
// is given against every java.nio buffer class), which the module's java.nio has to answer.

import type { int, long } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { Buffer } from './Buffer';

export class LongBuffer extends Buffer {
    private readonly hb: BigInt64Array;

    constructor(mark: int, pos: int, lim: int, cap: int, hb: BigInt64Array) {
        super(mark, pos, lim, cap);
        this.hb = hb;
    }

    // java.nio.LongBuffer.allocate(I)Ljava/nio/LongBuffer;
    static allocate(capacity: number): LongBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        return new LongBuffer(-1, 0, cap, cap, new BigInt64Array(cap));
    }

    // java.nio.LongBuffer.wrap([J)Ljava/nio/LongBuffer;
    static wrap$whole(array: BigInt64Array | null): LongBuffer {
        const a = array!;
        return LongBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.LongBuffer.wrap([JII)Ljava/nio/LongBuffer;
    static wrap$range(array: BigInt64Array | null, offset: number, length: number): LongBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        return new LongBuffer(-1, off, lim, a.length, a);
    }

    // java.nio.LongBuffer.get()J
    get$next(): long {
        return this.hb[this.nextGetIndex(1)];
    }

    // java.nio.LongBuffer.get(I)J
    get$at(index: number): long {
        return this.hb[this.checkIndex(index | 0, 1)];
    }

    // java.nio.LongBuffer.put(J)Ljava/nio/LongBuffer;
    put$value(value: long): LongBuffer {
        this.hb[this.nextPutIndex(1)] = value;
        return this;
    }

    // java.nio.LongBuffer.put(IJ)Ljava/nio/LongBuffer;
    put$at(index: number, value: long): LongBuffer {
        this.hb[this.checkIndex(index | 0, 1)] = value;
        return this;
    }

    // java.nio.LongBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        // a heap buffer's, as std's
        return ByteOrder.nativeOrder();
    }

    protected storageKind(): int {
        return 5;
    }

    protected override storageArray(): BigInt64Array {
        return this.hb;
    }

    protected override storageBase(): int {
        return 0;
    }

    // java.nio.LongBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.LongBuffer.hasArray()Z
    hasArray(): boolean {
        return true;
    }

    // java.nio.LongBuffer.array()[J
    array(): BigInt64Array {
        return this.hb;
    }

    // java.nio.LongBuffer.arrayOffset()I
    arrayOffset(): number {
        return 0;
    }
}

export default LongBuffer;

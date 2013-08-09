// java.nio.CharBuffer for the WasmGC build (see Buffer.ts here): std's, compiled into the module.
// Its storage: its own char[] (allocate, wrap), as std's (which has no ByteBuffer view of chars).
// A client may name the class without making one (jaggl's opengl, 555-578, tests each Buffer it
// is given against every java.nio buffer class), which the module's java.nio has to answer.

import type { char, int } from '../../../std/jvm';
import { IndexOutOfBoundsException } from '../../../std/java/lang/IndexOutOfBoundsException';
import ByteOrder from '../../../std/java/nio/ByteOrder';
import { Buffer } from './Buffer';

export class CharBuffer extends Buffer {
    private readonly hb: Uint16Array;

    constructor(mark: int, pos: int, lim: int, cap: int, hb: Uint16Array) {
        super(mark, pos, lim, cap);
        this.hb = hb;
    }

    // java.nio.CharBuffer.allocate(I)Ljava/nio/CharBuffer;
    static allocate(capacity: number): CharBuffer {
        const cap: int = capacity | 0;
        if (cap < 0) {
            throw new Error('IllegalArgumentException: capacity < 0: (' + cap + ' < 0)');
        }
        return new CharBuffer(-1, 0, cap, cap, new Uint16Array(cap));
    }

    // java.nio.CharBuffer.wrap([C)Ljava/nio/CharBuffer;
    static wrap$whole(array: Uint16Array | null): CharBuffer {
        const a = array!;
        return CharBuffer.wrap$range(a, 0, a.length);
    }

    // java.nio.CharBuffer.wrap([CII)Ljava/nio/CharBuffer;
    static wrap$range(array: Uint16Array | null, offset: number, length: number): CharBuffer {
        const a = array!;
        const off: int = offset | 0;
        const lim: int = (off + (length | 0)) | 0;
        if (lim > a.length || lim < 0 || off > lim || off < 0) {
            throw new IndexOutOfBoundsException();
        }
        return new CharBuffer(-1, off, lim, a.length, a);
    }

    // java.nio.CharBuffer.get()C
    get$next(): char {
        return this.hb[this.nextGetIndex(1)];
    }

    // java.nio.CharBuffer.get(I)C
    get$at(index: number): char {
        return this.hb[this.checkIndex(index | 0, 1)];
    }

    // java.nio.CharBuffer.put(C)Ljava/nio/CharBuffer;
    put$value(value: char): CharBuffer {
        this.hb[this.nextPutIndex(1)] = value;
        return this;
    }

    // java.nio.CharBuffer.put(IC)Ljava/nio/CharBuffer;
    put$at(index: number, value: char): CharBuffer {
        this.hb[this.checkIndex(index | 0, 1)] = value;
        return this;
    }

    // java.nio.CharBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        // a heap buffer's, as std's
        return ByteOrder.nativeOrder();
    }

    protected storageKind(): int {
        return 4;
    }

    protected override storageArray(): Uint16Array {
        return this.hb;
    }

    protected override storageBase(): int {
        return 0;
    }

    // java.nio.CharBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.CharBuffer.hasArray()Z
    hasArray(): boolean {
        return true;
    }

    // java.nio.CharBuffer.array()[C
    array(): Uint16Array {
        return this.hb;
    }

    // java.nio.CharBuffer.arrayOffset()I
    arrayOffset(): number {
        return 0;
    }
}

export default CharBuffer;

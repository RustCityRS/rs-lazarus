// Copied by rs-lazarus from its std/src/java/nio/CharBuffer.ts into the RuneScape 2 (rev 555)
// client (built 2009-09-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import Buffer, { type BufferStorage, createCapacityException, indexOutOfBounds, unsupportedOperation } from './Buffer';
import ByteOrder from './ByteOrder';

// java.nio.CharBuffer
export default class CharBuffer extends Buffer {
    private readonly hb: Uint16Array | null;
    private readonly offset: number;
    private readonly address: number;
    private readonly bigEndian: boolean;
    private readonly direct: boolean;

    constructor(mark: number, pos: number, lim: number, cap: number, hb: Uint16Array | null, offset: number, data: DataView | BufferStorage, address: number, bigEndian: boolean, direct: boolean) {
        super(mark, pos, lim, cap, data);
        this.hb = hb;
        this.offset = offset;
        this.address = address;
        this.bigEndian = bigEndian;
        this.direct = direct;
    }

    // java.nio.CharBuffer.allocate(I)Ljava/nio/CharBuffer;
    static allocate(capacity: number): CharBuffer {
        if (capacity < 0) {
            throw createCapacityException(capacity);
        }
        const hb = new Uint16Array(capacity);
        return new CharBuffer(-1, 0, capacity, capacity, hb, 0, new DataView(hb.buffer, hb.byteOffset, hb.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    // java.nio.CharBuffer.wrap([C)Ljava/nio/CharBuffer;
    static wrap(array: Uint16Array | null): CharBuffer;
    // java.nio.CharBuffer.wrap([CII)Ljava/nio/CharBuffer;
    static wrap(array: Uint16Array | null, offset: number, length: number): CharBuffer;
    static wrap(array: Uint16Array | null, offset?: number, length?: number): CharBuffer {
        if (offset === undefined || length === undefined) {
            const whole = requireNonNull(array);
            return CharBuffer.wrap(whole, 0, whole.length);
        }
        const buf = requireNonNull(array);
        const lim = (offset + length) | 0;
        if (lim > buf.length || lim < 0 || offset > lim || offset < 0) {
            throw indexOutOfBounds();
        }
        return new CharBuffer(-1, offset, lim, buf.length, buf, 0, new DataView(buf.buffer, buf.byteOffset, buf.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    private ix(i: number): number {
        return this.address + i * 2;
    }

    // java.nio.CharBuffer.get()C
    get(): number;
    // java.nio.CharBuffer.get(I)C
    get(index: number): number;
    get(index?: number): number {
        if (index === undefined) {
            return this.data.getUint16(this.ix(this.nextGetIndex()), !this.bigEndian);
        }
        return this.data.getUint16(this.ix(this.checkIndex(index)), !this.bigEndian);
    }

    // java.nio.CharBuffer.put(C)Ljava/nio/CharBuffer;
    put(value: number): this;
    // java.nio.CharBuffer.put(IC)Ljava/nio/CharBuffer;
    put(index: number, value: number): this;
    put(first: number, second?: number): this {
        if (second === undefined) {
            this.data.setUint16(this.ix(this.nextPutIndex()), first & 0xffff, !this.bigEndian);
            return this;
        }
        this.data.setUint16(this.ix(this.checkIndex(first)), second & 0xffff, !this.bigEndian);
        return this;
    }

    // java.nio.CharBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    // java.nio.CharBuffer.isDirect()Z
    isDirect(): boolean {
        return this.direct;
    }

    // java.nio.CharBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.CharBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.CharBuffer.array()[C
    array(): Uint16Array {
        if (this.hb === null) {
            throw unsupportedOperation();
        }
        return this.hb;
    }

    // java.nio.CharBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw unsupportedOperation();
        }
        return this.offset;
    }

    storageBytes(): Uint8Array {
        return new Uint8Array(this.data.buffer, this.data.byteOffset + this.address, this.capacity() << 1);
    }
}

export { CharBuffer };

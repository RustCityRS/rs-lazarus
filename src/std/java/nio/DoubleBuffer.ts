// Copied by rs-lazarus from its std/src/java/nio/DoubleBuffer.ts into the RuneScape 2 (rev 568)
// client (built 2009-10-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import Buffer, { type BufferStorage, createCapacityException, indexOutOfBounds, unsupportedOperation } from './Buffer';
import ByteOrder from './ByteOrder';

// java.nio.DoubleBuffer
export default class DoubleBuffer extends Buffer {
    private readonly hb: Float64Array | null;
    private readonly offset: number;
    private readonly address: number;
    private readonly bigEndian: boolean;
    private readonly direct: boolean;

    constructor(mark: number, pos: number, lim: number, cap: number, hb: Float64Array | null, offset: number, data: DataView | BufferStorage, address: number, bigEndian: boolean, direct: boolean) {
        super(mark, pos, lim, cap, data);
        this.hb = hb;
        this.offset = offset;
        this.address = address;
        this.bigEndian = bigEndian;
        this.direct = direct;
    }

    // java.nio.DoubleBuffer.allocate(I)Ljava/nio/DoubleBuffer;
    static allocate(capacity: number): DoubleBuffer {
        if (capacity < 0) {
            throw createCapacityException(capacity);
        }
        const hb = new Float64Array(capacity);
        return new DoubleBuffer(-1, 0, capacity, capacity, hb, 0, new DataView(hb.buffer, hb.byteOffset, hb.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    // java.nio.DoubleBuffer.wrap([D)Ljava/nio/DoubleBuffer;
    static wrap(array: Float64Array | null): DoubleBuffer;
    // java.nio.DoubleBuffer.wrap([DII)Ljava/nio/DoubleBuffer;
    static wrap(array: Float64Array | null, offset: number, length: number): DoubleBuffer;
    static wrap(array: Float64Array | null, offset?: number, length?: number): DoubleBuffer {
        if (offset === undefined || length === undefined) {
            const whole = requireNonNull(array);
            return DoubleBuffer.wrap(whole, 0, whole.length);
        }
        const buf = requireNonNull(array);
        const lim = (offset + length) | 0;
        if (lim > buf.length || lim < 0 || offset > lim || offset < 0) {
            throw indexOutOfBounds();
        }
        return new DoubleBuffer(-1, offset, lim, buf.length, buf, 0, new DataView(buf.buffer, buf.byteOffset, buf.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    private ix(i: number): number {
        return this.address + i * 8;
    }

    // java.nio.DoubleBuffer.get()D
    get(): number;
    // java.nio.DoubleBuffer.get(I)D
    get(index: number): number;
    get(index?: number): number {
        if (index === undefined) {
            return this.data.getFloat64(this.ix(this.nextGetIndex()), !this.bigEndian);
        }
        return this.data.getFloat64(this.ix(this.checkIndex(index)), !this.bigEndian);
    }

    // java.nio.DoubleBuffer.put(D)Ljava/nio/DoubleBuffer;
    put(value: number): this;
    // java.nio.DoubleBuffer.put(ID)Ljava/nio/DoubleBuffer;
    put(index: number, value: number): this;
    put(first: number, second?: number): this {
        if (second === undefined) {
            this.data.setFloat64(this.ix(this.nextPutIndex()), first, !this.bigEndian);
            return this;
        }
        this.data.setFloat64(this.ix(this.checkIndex(first)), second, !this.bigEndian);
        return this;
    }

    // java.nio.DoubleBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    // java.nio.DoubleBuffer.isDirect()Z
    isDirect(): boolean {
        return this.direct;
    }

    // java.nio.DoubleBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.DoubleBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.DoubleBuffer.array()[D
    array(): Float64Array {
        if (this.hb === null) {
            throw unsupportedOperation();
        }
        return this.hb;
    }

    // java.nio.DoubleBuffer.arrayOffset()I
    arrayOffset(): number {
        if (this.hb === null) {
            throw unsupportedOperation();
        }
        return this.offset;
    }

    storageBytes(): Uint8Array {
        return new Uint8Array(this.data.buffer, this.data.byteOffset + this.address, this.capacity() << 3);
    }
}

export { DoubleBuffer };

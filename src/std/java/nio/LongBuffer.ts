// Copied by rs-lazarus from its std/src/java/nio/LongBuffer.ts into the RuneScape 2 (rev 555)
// client (built 2009-09-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import Buffer, { type BufferStorage, createCapacityException, indexOutOfBounds, unsupportedOperation } from './Buffer';
import ByteOrder from './ByteOrder';

// java.nio.LongBuffer
export default class LongBuffer extends Buffer {
    private readonly hb: BigInt64Array | null;
    private readonly offset: number;
    private readonly address: number;
    private readonly bigEndian: boolean;
    private readonly direct: boolean;

    constructor(mark: number, pos: number, lim: number, cap: number, hb: BigInt64Array | null, offset: number, data: DataView | BufferStorage, address: number, bigEndian: boolean, direct: boolean) {
        super(mark, pos, lim, cap, data);
        this.hb = hb;
        this.offset = offset;
        this.address = address;
        this.bigEndian = bigEndian;
        this.direct = direct;
    }

    // java.nio.LongBuffer.allocate(I)Ljava/nio/LongBuffer;
    static allocate(capacity: number): LongBuffer {
        if (capacity < 0) {
            throw createCapacityException(capacity);
        }
        const hb = new BigInt64Array(capacity);
        return new LongBuffer(-1, 0, capacity, capacity, hb, 0, new DataView(hb.buffer, hb.byteOffset, hb.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    // java.nio.LongBuffer.wrap([J)Ljava/nio/LongBuffer;
    static wrap(array: BigInt64Array | null): LongBuffer;
    // java.nio.LongBuffer.wrap([JII)Ljava/nio/LongBuffer;
    static wrap(array: BigInt64Array | null, offset: number, length: number): LongBuffer;
    static wrap(array: BigInt64Array | null, offset?: number, length?: number): LongBuffer {
        if (offset === undefined || length === undefined) {
            const whole = requireNonNull(array);
            return LongBuffer.wrap(whole, 0, whole.length);
        }
        const buf = requireNonNull(array);
        const lim = (offset + length) | 0;
        if (lim > buf.length || lim < 0 || offset > lim || offset < 0) {
            throw indexOutOfBounds();
        }
        return new LongBuffer(-1, offset, lim, buf.length, buf, 0, new DataView(buf.buffer, buf.byteOffset, buf.byteLength), 0, ByteOrder.nativeOrder() === ByteOrder.BIG_ENDIAN, false);
    }

    private ix(i: number): number {
        return this.address + i * 8;
    }

    // java.nio.LongBuffer.get()J
    get(): bigint;
    // java.nio.LongBuffer.get(I)J
    get(index: number): bigint;
    get(index?: number): bigint {
        if (index === undefined) {
            return this.data.getBigInt64(this.ix(this.nextGetIndex()), !this.bigEndian);
        }
        return this.data.getBigInt64(this.ix(this.checkIndex(index)), !this.bigEndian);
    }

    // java.nio.LongBuffer.put(J)Ljava/nio/LongBuffer;
    put(value: bigint): this;
    // java.nio.LongBuffer.put(IJ)Ljava/nio/LongBuffer;
    put(index: number, value: bigint): this;
    put(first: bigint | number, second?: bigint): this {
        if (second === undefined) {
            this.data.setBigInt64(this.ix(this.nextPutIndex()), first as bigint, !this.bigEndian);
            return this;
        }
        this.data.setBigInt64(this.ix(this.checkIndex(first as number)), second, !this.bigEndian);
        return this;
    }

    // java.nio.LongBuffer.order()Ljava/nio/ByteOrder;
    order(): ByteOrder {
        return this.bigEndian ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    }

    // java.nio.LongBuffer.isDirect()Z
    isDirect(): boolean {
        return this.direct;
    }

    // java.nio.LongBuffer.isReadOnly()Z
    isReadOnly(): boolean {
        return false;
    }

    // java.nio.LongBuffer.hasArray()Z
    hasArray(): boolean {
        return this.hb !== null;
    }

    // java.nio.LongBuffer.array()[J
    array(): BigInt64Array {
        if (this.hb === null) {
            throw unsupportedOperation();
        }
        return this.hb;
    }

    // java.nio.LongBuffer.arrayOffset()I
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

export { LongBuffer };

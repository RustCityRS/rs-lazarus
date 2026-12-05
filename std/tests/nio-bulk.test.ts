import { expect, test } from 'bun:test';
import { IndexOutOfBoundsException } from '../src/java/lang/IndexOutOfBoundsException';
import { NullPointerException } from '../src/java/lang/NullPointerException';
import { UnsupportedOperationException } from '../src/java/lang/UnsupportedOperationException';
import BufferOverflowException from '../src/java/nio/BufferOverflowException';
import BufferUnderflowException from '../src/java/nio/BufferUnderflowException';
import ByteBuffer from '../src/java/nio/ByteBuffer';
import ByteOrder from '../src/java/nio/ByteOrder';
import FloatBuffer from '../src/java/nio/FloatBuffer';
import IntBuffer from '../src/java/nio/IntBuffer';
import ShortBuffer from '../src/java/nio/ShortBuffer';

test('NIO array transfers preserve raw float bits, byte order and slice offsets', () => {
    const bits = Uint32Array.of(0, 0, 0x7f812345, 0x80000000, 0xffa13371);
    const source = new Float32Array(bits.buffer, 4, 4);
    for (const order of [ByteOrder.BIG_ENDIAN, ByteOrder.LITTLE_ENDIAN]) {
        const bytes = new Uint8Array(48).fill(0xcc);
        const slice = ByteBuffer.wrap(bytes.subarray(5, 38)).position(2).slice().order(order).position(2);
        const floats = slice.asFloatBuffer().position(1);
        floats.put(source, 1, 3);
        expect(floats.position()).toBe(4);
        const expected = new Uint8Array(48).fill(0xcc);
        const raw = new DataView(expected.buffer);
        for (let i = 0; i < 3; i++) raw.setUint32(13 + 4 * i, bits[2 + i], order === ByteOrder.LITTLE_ENDIAN);
        expect(bytes).toEqual(expected);

        const dest = new Int32Array(6).fill(-1);
        const ints = slice.asIntBuffer().position(1);
        ints.get(dest.subarray(1), 1, 3);
        expect(ints.position()).toBe(4);
        expect(Array.from(dest)).toEqual([-1, -1, bits[2] | 0, bits[3] | 0, bits[4] | 0, -1]);
    }
});

test('NIO transfers handle overlapping array storage in both directions', () => {
    const words = Int32Array.of(1, 2, 3, 4, 5);
    const ints = IntBuffer.wrap(words);
    ints.position(1).put(words, 0, 4);
    expect(Array.from(words)).toEqual([1, 1, 2, 3, 4]);
    ints.position(1).get(words, 0, 4);
    expect(Array.from(words)).toEqual([1, 2, 3, 4, 4]);

    // A browser adapter can also present the same bytes through differently ordered views.
    const opposite = ByteOrder.nativeOrder() === ByteOrder.LITTLE_ENDIAN ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN;
    const view = ByteBuffer.wrap(new Uint8Array(words.buffer)).order(opposite).asIntBuffer();
    view.position(1).put(words, 0, 4);
    expect([1, 2, 3, 4].map(i => view.get(i))).toEqual([1, 2, 3, 4]);

    const shorts = Int16Array.of(0x1234, -2, 32767, -32768);
    ShortBuffer.wrap(shorts).position(1).put(shorts, 0, 3);
    expect(Array.from(shorts)).toEqual([0x1234, 0x1234, -2, 32767]);
});

test('NIO buffer transfers preserve overlapping raw float bits in both byte orders', () => {
    for (const order of [ByteOrder.LITTLE_ENDIAN, ByteOrder.BIG_ENDIAN]) {
        const backing = Uint32Array.of(0x7f812345, 0x80000000, 0xffa12345, 0);
        const bytes = ByteBuffer.wrap(new Uint8Array(backing.buffer));
        const source = bytes.order(ByteOrder.nativeOrder()).asFloatBuffer().limit(3);
        const target = bytes.order(order).asFloatBuffer().position(1);
        target.put(source);
        const result = new DataView(backing.buffer);
        expect([4, 8, 12].map(offset => result.getUint32(offset, order === ByteOrder.LITTLE_ENDIAN)))
            .toEqual([0x7f812345, 0x80000000, 0xffa12345]);
        expect(source.position()).toBe(3);
        expect(target.position()).toBe(4);
    }
});

test('empty pinned NIO views refresh once when WebAssembly memory grows', () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 2 });
    const storage = ByteBuffer.allocateDirect(0).storage;
    let refreshes = 0;
    storage.pin(() => () => {
        refreshes++;
        return new Uint8Array(memory.buffer, 8, 0);
    });
    expect(storage.bytes.byteOffset).toBe(8);
    expect(storage.data.byteLength).toBe(0);
    expect(refreshes).toBe(1);
    memory.grow(1);
    expect(storage.data.buffer).toBe(memory.buffer);
    expect(storage.bytes.byteOffset).toBe(8);
    expect(refreshes).toBe(2);
});

test('NIO bulk errors keep the Java exception class, position and contents', () => {
    const data = Int32Array.of(11, 22);
    const ints = IntBuffer.wrap(data).position(2);
    expect(() => ints.put(data, 2, 1)).toThrow(IndexOutOfBoundsException);
    expect(() => ints.get(data, -1, 0)).toThrow(IndexOutOfBoundsException);
    expect(() => ints.put(null, 0, 0)).toThrow(NullPointerException);
    expect(() => ints.put(data, 0, 1)).toThrow(BufferOverflowException);
    expect(() => ints.get(data, 0, 1)).toThrow(BufferUnderflowException);
    expect(ints.put(data, 2, 0).get(data, 2, 0).position()).toBe(2);
    expect(Array.from(data)).toEqual([11, 22]);

    const readonly = FloatBuffer.allocate(2).asReadOnlyBuffer();
    expect(() => readonly.put(null, -1, 1)).toThrow(UnsupportedOperationException);
    expect(readonly.position()).toBe(0);
});

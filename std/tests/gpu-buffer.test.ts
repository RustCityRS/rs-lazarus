import { expect, test } from 'bun:test';
import type { GpuDevice } from '../src/gpu';
import { BufferObject, StaticBufferStores } from '../src/gpu/BufferObject';
import { ClientVertexSnapshot } from '../src/gpu/ClientVertexRange';
import { GLX as GL } from '../src/gpu/GlEnums';

test('client vertex snapshots reuse only aligned, unchanged bytes across views of a mutable buffer', () => {
    const source = Uint8Array.from({ length: 64 }, (_, i) => i);
    const snapshot = new ClientVertexSnapshot();
    snapshot.capture(source.subarray(8, 48));
    const alias = source.subarray(12);
    const range = { start: 4, end: 36 };
    expect(snapshot.offsetOf(alias, range)).toBe(8);
    expect(snapshot.offsetOf(alias, { start: 3, end: 36 })).toBe(-1);
    expect(snapshot.offsetOf(source, { start: 4, end: 12 })).toBe(-1);
    source[15]++;
    expect(snapshot.offsetOf(alias, range)).toBe(8);
    source[47]++;
    expect(snapshot.offsetOf(alias, range)).toBe(-1);
    snapshot.capture(source.subarray(8, 20));
    expect(snapshot.offsetOf(alias, { start: 0, end: 8 })).toBe(4);
    expect(snapshot.offsetOf(alias, { start: 0, end: 9 })).toBe(-1);
});

function recordingGpu() {
    const writes: Array<[number, number]> = [];
    const backing = new Map<GPUBuffer, Uint8Array>();
    const gpu = {
        epoch: 1,
        acquireBuffer(size: number) {
            const buffer = { size } as GPUBuffer;
            backing.set(buffer, new Uint8Array(size).fill(255));
            return buffer;
        },
        device: {
            queue: {
                writeBuffer(target: GPUBuffer, offset: number, data: Uint8Array, start = 0, length = data.length) {
                    writes.push([offset, length]);
                    backing.get(target)!.set(data.subarray(start, start + length), offset);
                }
            }
        }
    } as unknown as GpuDevice;
    return { gpu, writes, backing };
}

test('buffer uploads preserve bytes on partial writes, same-frame renames and escaped CPU views', () => {
    const { gpu, writes, backing } = recordingGpu();
    const buffer = new BufferObject(1);
    const retired: GPUBuffer[] = [];
    const retire = (old: GPUBuffer) => retired.push(old);
    buffer.setData(15, Uint8Array.from({ length: 15 }, (_, i) => i), GL.GL_STATIC_DRAW);
    const first = buffer.realizeSlice(gpu, retire).buffer;
    expect(writes.pop()).toEqual([0, 16]);

    gpu.epoch++;
    buffer.setSubData(5, Uint8Array.of(55));
    buffer.setSubData(10, Uint8Array.of(100));
    expect(buffer.realizeSlice(gpu, retire).buffer).toBe(first);
    expect(writes.pop()).toEqual([4, 8]);
    const beforeRename = [0, 1, 2, 3, 4, 55, 6, 7, 8, 9, 100, 11, 12, 13, 14, 0];
    expect(Array.from(backing.get(first)!)).toEqual(beforeRename);

    buffer.setSubData(14, Uint8Array.of(140));
    const second = buffer.realizeSlice(gpu, retire).buffer;
    expect(second).not.toBe(first);
    expect(retired).toEqual([first]);
    expect(writes.pop()).toEqual([0, 16]);
    expect(Array.from(backing.get(first)!)).toEqual(beforeRename);
    beforeRename[14] = 140;
    expect(Array.from(backing.get(second)!)).toEqual(beforeRename);

    gpu.epoch++;
    buffer.setSubData(14, Uint8Array.of(141));
    buffer.realizeSlice(gpu, retire);
    expect(writes.pop()).toEqual([12, 4]);
    expect(Array.from(backing.get(second)!.slice(12))).toEqual([12, 13, 141, 0]);

    gpu.epoch++;
    buffer.data[1] = 11;
    buffer.setSubData(14, Uint8Array.of(142));
    buffer.realizeSlice(gpu, retire);
    expect(writes.pop()).toEqual([0, 16]);
    expect(backing.get(second)![1]).toBe(11);
});

test('an exposed static store stays observable across subdata and detaches on replacement', () => {
    const { gpu, writes, backing } = recordingGpu();
    const stores = new StaticBufferStores();
    const buffer = new BufferObject(1, stores);
    const contents = new Uint8Array(64).fill(20);
    buffer.setData(contents.length, contents, GL.GL_STATIC_DRAW);
    const oldView = buffer.data;
    const other = new BufferObject(2, stores);
    other.setData(contents.length, contents, GL.GL_STATIC_DRAW);
    const retire = () => {};

    buffer.setSubData(0, Uint8Array.of(44));
    const target = buffer.realizeSlice(gpu, retire).buffer;
    expect(oldView[0]).toBe(44);
    expect(other.data[0]).toBe(20);

    gpu.epoch++;
    oldView[7] = 77;
    buffer.setSubData(60, Uint8Array.of(99));
    buffer.realizeSlice(gpu, retire);
    expect(writes.pop()).toEqual([0, 64]);
    expect(backing.get(target)![7]).toBe(77);

    gpu.epoch++;
    buffer.setData(contents.length, null, GL.GL_STATIC_DRAW);
    oldView[7] = 88;
    buffer.realizeSlice(gpu, retire);
    expect(backing.get(target)![7]).toBe(0);
    expect(oldView[60]).toBe(99);
});

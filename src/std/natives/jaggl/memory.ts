// Copied by rs-lazarus from its std/src/natives/jaggl/memory.ts into the RuneScape 3 (rev 804)
// client (built 2014-04-23), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jaggl.memory (RS2 581..604): `jaggl/memory/NativeHeap` and `jaggl/memory/NativeStream`.
//
// Precursor to `jaclib.memory.heap.NativeHeap` and `jaclib.memory.Stream`, shipped inside
// `jaggl.dll`. `put` and `get` take `(handle, bytes, nativeOffset, length)` with Java offset 0.

import { jniGetField, jniSetField, type ScriptClass } from '../../jvm/jni';
import * as memory from '../memory';

interface Heap {
    readonly capacity: number;
    readonly buffers: Map<number, bigint>;
    nextHandle: number;
}

const heaps = new Map<bigint, Heap>();
let nextPeer = 1n;

function heapOf(self: object): Heap {
    const heap = heaps.get(jniGetField<bigint>(self, 'peer:J'));
    if (heap === undefined) throw new Error('IllegalStateException: native heap is not allocated');
    return heap;
}

function bufferAddress(self: object, handle: number): bigint {
    const address = heapOf(self).buffers.get(handle);
    if (address === undefined) throw new Error(`IllegalArgumentException: no heap buffer ${handle}`);
    return address;
}

export const JagglNativeHeap: ScriptClass = {
    natives: {
        'allocateHeap(I)V': (self: object, size: number) => {
            const peer = nextPeer++;
            heaps.set(peer, { capacity: size, buffers: new Map(), nextHandle: 1 });
            jniSetField(self, 'peer:J', peer);
        },
        'deallocateHeap()V': (self: object) => {
            const peer = jniGetField<bigint>(self, 'peer:J');
            const heap = heaps.get(peer);
            if (heap !== undefined) {
                for (const address of heap.buffers.values()) memory.free(address);
                heaps.delete(peer);
            }
            jniSetField(self, 'peer:J', 0n);
        },
        'allocateBuffer(I)I': (self: object, size: number) => {
            const heap = heapOf(self);
            const handle = heap.nextHandle++;
            heap.buffers.set(handle, memory.allocate(size));
            return handle;
        },
        'deallocateBuffer(I)V': (self: object, handle: number) => {
            const heap = heaps.get(jniGetField<bigint>(self, 'peer:J'));
            const address = heap?.buffers.get(handle);
            if (heap === undefined || address === undefined) return;
            heap.buffers.delete(handle);
            memory.free(address);
        },
        'getBufferAddress(I)J': (self: object, handle: number) => bufferAddress(self, handle),
        'put(I[BII)V': (self: object, handle: number, src: Int8Array, dstOffset: number, length: number) => {
            memory.write(bufferAddress(self, handle), dstOffset, src, 0, length);
        },
        'get(I[BII)V': (self: object, handle: number, dst: Int8Array, srcOffset: number, length: number) => {
            memory.read(bufferAddress(self, handle), srcOffset, dst, 0, length);
        },
    },
};

const scratchFloat = new Float32Array(1);
const scratchInt = new Int32Array(scratchFloat.buffer);
const littleEndian = new Uint8Array(new Uint32Array([0x01020304]).buffer)[0] === 0x04;

export const JagglNativeStream: ScriptClass = {
    natives: {
        'floatToRawIntBits(F)I': (_cls: unknown, value: number) => {
            scratchFloat[0] = value;
            return scratchInt[0];
        },
        'getLSB(I)B': (_cls: unknown, value: number) => ((littleEndian ? value : value >>> 24) << 24) >> 24,
    },
};

// Copied by rs-lazarus from its std/src/natives/jaclib/memory/heap/NativeHeap.ts into the RuneScape
// 2 (rev 659) client (built 2011-07-25), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jaclib.memory.heap.NativeHeap: a pool the client sub-allocates buffers from by handle. Each
// buffer is a block of native memory (`natives/memory`) whose address other natives read
// (glBufferDataARBa) or write (hw3d).

import { jniGetField, jniSetField, type ScriptClass } from '../../../../jvm/jni';
import * as memory from '../../../memory';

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

export const NativeHeap: ScriptClass = {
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
        // Fresh blocks are zeroed, which covers the `zero` request.
        'allocateBuffer(IZ)I': (self: object, size: number) => {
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
        // jaclib.memory.heap.NativeHeap.copy(JJI)V copies between absolute native addresses.
        'copy(JJI)V': (_self: object, destination: bigint, source: bigint, length: number) => {
            if (length !== 0) {
                memory.view(destination, length).set(memory.view(source, length));
            }
        },
        'put(I[BIII)V': (self: object, handle: number, src: Int8Array, srcOffset: number, dstOffset: number, length: number) => {
            memory.write(bufferAddress(self, handle), dstOffset, src, srcOffset, length);
        },
        'get(I[BIII)V': (self: object, handle: number, dst: Int8Array, dstOffset: number, srcOffset: number, length: number) => {
            memory.read(bufferAddress(self, handle), srcOffset, dst, dstOffset, length);
        },
    },
};

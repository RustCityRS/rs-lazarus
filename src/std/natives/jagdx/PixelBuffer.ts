// Copied by rs-lazarus from its std/src/natives/jagdx/PixelBuffer.ts into the RuneScape 3 (rev 905)
// client (built 2019-04-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.PixelBuffer: where a texture or surface lock put the client's pixels (native memory), with
// its row and slice pitches.

import type { ScriptClass } from '../../jvm/jni';
import * as memory from '../memory';
import * as peers from '../peers';
import { LockBufferStruct } from './resources';

function lock(self: object): LockBufferStruct {
    const value = peers.nativeOf<LockBufferStruct>(self);
    if (value === null) throw new Error('IllegalStateException: PixelBuffer released');
    return value;
}

export const PixelBuffer: ScriptClass = {
    natives: {
        'init()V': (self: object) => {
            peers.attachPeer(self, new LockBufferStruct());
        },
        'getSize()I': (self: object) => lock(self).size,
        'getRowPitch()I': (self: object) => lock(self).rowPitch,
        'getSlicePitch()I': (self: object) => lock(self).slicePitch,
        'putub([BIII)V': (self: object, src: Int8Array, srcOffset: number, dstOffset: number, length: number) => {
            memory.write(lock(self).address, dstOffset, src, srcOffset, length);
        },
        'getub([BIII)V': (self: object, dst: Int8Array, dstOffset: number, srcOffset: number, length: number) => {
            memory.read(lock(self).address, srcOffset, dst, dstOffset, length);
        },
        // Ints in native (little-endian) order: an ARGB int is a D3DFMT_A8R8G8B8 texel.
        'puti([IIII)V': (self: object, src: Int32Array, srcOffset: number, dstByteOffset: number, count: number) => {
            if (count <= 0) return;
            memory.view(lock(self).address + BigInt(dstByteOffset), count * 4).set(new Uint8Array(src.buffer, src.byteOffset + srcOffset * 4, count * 4));
        },
        'geti([IIII)V': (self: object, dst: Int32Array, dstOffset: number, srcByteOffset: number, count: number) => {
            if (count <= 0) return;
            new Uint8Array(dst.buffer, dst.byteOffset + dstOffset * 4, count * 4).set(memory.view(lock(self).address + BigInt(srcByteOffset), count * 4));
        },
    },
};

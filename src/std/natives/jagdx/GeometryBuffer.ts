// Copied by rs-lazarus from its std/src/natives/jagdx/GeometryBuffer.ts into the RuneScape 2 (rev
// 663) client (built 2011-08-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.GeometryBuffer: where a vertex or index buffer lock put the client's bytes (native memory).

import type { ScriptClass } from '../../jvm/jni';
import * as memory from '../memory';
import * as peers from '../peers';
import { LockBufferStruct } from './resources';

function lock(self: object): LockBufferStruct {
    const value = peers.nativeOf<LockBufferStruct>(self);
    if (value === null) throw new Error('IllegalStateException: GeometryBuffer released');
    return value;
}

export const GeometryBuffer: ScriptClass = {
    natives: {
        'init()V': (self: object) => {
            peers.attachPeer(self, new LockBufferStruct());
        },
        // GeometryBuffer.getAddress()J also permits writes by Unsafe or another native library.
        'getAddress()J': (self: object) => {
            const buffer = lock(self);
            if (buffer.geometryWrites) buffer.geometryWrites.addressExposed = true;
            return buffer.address;
        },
        'getSize()I': (self: object) => lock(self).size,
        'putub([BIII)V': (self: object, src: Int8Array, srcOffset: number, dstOffset: number, length: number) => {
            const buffer = lock(self);
            memory.write(buffer.address, dstOffset, src, srcOffset, length);
            if (length > 0) buffer.geometryWrites?.include(buffer.geometryOffset + dstOffset, length);
        },
        'getub([BIII)V': (self: object, dst: Int8Array, dstOffset: number, srcOffset: number, length: number) => {
            memory.read(lock(self).address, srcOffset, dst, dstOffset, length);
        },
    },
};

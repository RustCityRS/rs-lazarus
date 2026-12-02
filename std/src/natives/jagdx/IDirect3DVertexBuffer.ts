// jagdx.IDirect3DVertexBuffer: a GL buffer object the client fills by locking it or from native memory.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { D3DERR_INVALIDCALL, type GeometryResource, type LockBufferStruct } from './resources';

export function geometry(self: object | null): GeometryResource | null {
    return peers.nativeOf<GeometryResource>(self);
}

export const IDirect3DVertexBuffer: ScriptClass = {
    natives: {
        'Lock(IIILjagdx/GeometryBuffer;)I': (self: object, offset: number, length: number, flags: number, out: object | null) => {
            const buffer = geometry(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            return buffer === null || lock === null ? D3DERR_INVALIDCALL : buffer.device.lockBuffer(buffer, offset, length, flags, lock);
        },
        'Unlock()I': (self: object) => {
            const buffer = geometry(self);
            return buffer === null ? D3DERR_INVALIDCALL : buffer.device.unlockBuffer(buffer);
        },
        '_Update(JIII)Z': (self: object, address: bigint, offset: number, length: number, _flags: number) => {
            const buffer = geometry(self);
            return buffer !== null && buffer.device.updateBuffer(buffer, offset, address, length);
        },
    },
};

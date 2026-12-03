// jagdx.IDirect3DIndexBuffer: a GL element buffer of 16- or 32-bit indices.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { bufferTransfers, geometry } from './IDirect3DVertexBuffer';
import { D3DERR_INVALIDCALL, type LockBufferStruct } from './resources';

export const IDirect3DIndexBuffer: ScriptClass = {
    natives: {
        ...bufferTransfers,
        'Lock(IIILjagdx/GeometryBuffer;)I': (self: object, offset: number, length: number, flags: number, out: object | null) => {
            const buffer = geometry(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            return buffer === null || lock === null ? D3DERR_INVALIDCALL : buffer.device.lockBuffer(buffer, offset, length, flags, lock);
        },
        'Unlock()I': (self: object) => {
            const buffer = geometry(self);
            return buffer === null ? D3DERR_INVALIDCALL : buffer.device.unlockBuffer(buffer);
        },
        '_Update(JII)Z': (self: object, address: bigint, offset: number, length: number) => {
            const buffer = geometry(self);
            return buffer !== null && buffer.device.updateBuffer(buffer, offset, address, length);
        },
    },
};

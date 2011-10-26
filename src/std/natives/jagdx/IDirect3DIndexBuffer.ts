// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DIndexBuffer.ts into the RuneScape 2
// (rev 671) client (built 2011-10-26), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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

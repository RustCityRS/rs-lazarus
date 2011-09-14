// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DVertexBuffer.ts into the RuneScape 2
// (rev 665) client (built 2011-09-14), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DVertexBuffer: a GL buffer object the client fills by locking it or from native memory.

import type { ScriptClass } from '../../jvm/jni';
import * as memory from '../memory';
import * as peers from '../peers';
import { D3D_OK, D3DERR_INVALIDCALL, type GeometryResource, LockBufferStruct } from './resources';

export function geometry(self: object | null): GeometryResource | null {
    return peers.nativeOf<GeometryResource>(self);
}

/** 742 IDirect3DVertexBuffer and IDirect3DIndexBuffer share the D3D9 Lock, Unlock and bulk-copy ABI. */
export const bufferTransfers: ScriptClass['natives'] = {
    // 742 jagdx.IDirect3DVertexBuffer.Lock(JIII)J (also jagdx.IDirect3DIndexBuffer)
    'Lock(JIII)J': (_cls, handle, offset, size, flags) => {
        const buffer = peers.peerObject<GeometryResource>(handle);
        if (!buffer) return 0n;
        const lock = new LockBufferStruct();
        return buffer.device.lockBuffer(buffer, offset, size, flags, lock) === D3D_OK ? lock.address : 0n;
    },
    // 742 jagdx.IDirect3DVertexBuffer.Unlock(J)V (also jagdx.IDirect3DIndexBuffer)
    'Unlock(J)V': (_cls, handle) => {
        const buffer = peers.peerObject<GeometryResource>(handle);
        if (buffer) buffer.device.unlockBuffer(buffer);
    },
    // 742 jagdx.IDirect3DVertexBuffer.Upload(JIIIJ)I (also jagdx.IDirect3DIndexBuffer)
    'Upload(JIIIJ)I': (_cls, handle, offset, size, _flags, address) => {
        const buffer = peers.peerObject<GeometryResource>(handle);
        return buffer?.device.updateBuffer(buffer, offset, address, size) ? D3D_OK : D3DERR_INVALIDCALL;
    },
    // 742 jagdx.IDirect3DVertexBuffer.Download(JIIIJ)I (also jagdx.IDirect3DIndexBuffer)
    'Download(JIIIJ)I': (_cls, handle, offset, size, _flags, address) => {
        const buffer = peers.peerObject<GeometryResource>(handle);
        if (!buffer || offset < 0 || size < 0 || offset + size > buffer.size) return D3DERR_INVALIDCALL;
        const bytes = buffer.device.gl.bufferBytes(buffer.name);
        if (!bytes || !memory.owns(Number(address), size)) return D3DERR_INVALIDCALL;
        memory.write(address, 0, bytes, offset, size);
        return D3D_OK;
    },
};

export const IDirect3DVertexBuffer: ScriptClass = {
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
        '_Update(JIII)Z': (self: object, address: bigint, offset: number, length: number, _flags: number) => {
            const buffer = geometry(self);
            return buffer !== null && buffer.device.updateBuffer(buffer, offset, address, length);
        },
    },
};

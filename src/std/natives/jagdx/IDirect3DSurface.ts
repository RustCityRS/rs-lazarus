// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DSurface.ts into the RuneScape 3 (rev
// 793) client (built 2014-01-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DSurface: memory surfaces lock in place (StretchRect copies the back buffer into one);
// the back buffer and depth buffer themselves cannot be locked.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { SurfaceKind, D3D_OK, D3DERR_INVALIDCALL, type LockBufferStruct, type SurfaceResource } from './resources';

export const IDirect3DSurface: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DSurface.Upload/Download(JIIIIIIJ)I use native byte pitches.
        // 742 jagdx.IDirect3DSurface.Upload(JIIIIIIJ)I
        'Upload(JIIIIIIJ)I': (_cls, handle, x, y, w, h, pitch, _flags, address) => {
            const surface = peers.peerObject<SurfaceResource>(handle);
            return surface?.device?.transferSurface(surface, true, x, y, w, h, pitch, address) ?? D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DSurface.Download(JIIIIIIJ)I
        'Download(JIIIIIIJ)I': (_cls, handle, x, y, w, h, pitch, _flags, address) => {
            const surface = peers.peerObject<SurfaceResource>(handle);
            return surface?.device?.transferSurface(surface, false, x, y, w, h, pitch, address) ?? D3DERR_INVALIDCALL;
        },
        'LockRect(IIIIILjagdx/PixelBuffer;)I': (self: object, x: number, y: number, width: number, height: number, _flags: number, out: object | null) => {
            const surface = peers.nativeOf<SurfaceResource>(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            if (surface === null || lock === null || surface.kind !== SurfaceKind.Memory) return D3DERR_INVALIDCALL;
            if (x < 0 || y < 0 || width < 0 || height < 0 || x + width > surface.width || y + height > surface.height) return D3DERR_INVALIDCALL;
            const pitch = surface.width * 4;
            const offset = y * pitch + x * 4;
            lock.set(surface.address() + BigInt(offset), surface.width * surface.height * 4 - offset, pitch, 0);
            return D3D_OK;
        },
        'UnlockRect()Z': (self: object) => peers.nativeOf<SurfaceResource>(self)?.kind === SurfaceKind.Memory,
    },
};

// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DVolumeTexture.ts into the RuneScape
// 3 (rev 851) client (built 2015-07-28), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DVolumeTexture: a 3D GL texture, written by locking a box of a level.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { texture } from './IDirect3DTexture';
import { D3DERR_INVALIDCALL, type LockBufferStruct, type TextureResource } from './resources';

export const IDirect3DVolumeTexture: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DVolumeTexture copies the requested region using the caller's byte pitch.
        // 742 jagdx.IDirect3DVolumeTexture.Upload(JIIIIIIIIIJ)I
        'Upload(JIIIIIIIIIJ)I': (_cls, h, level, x, y, z, w, height, depth, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, true, 0, level, x, y, z, w, height, depth, pitch, address) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DVolumeTexture.Download(JIIIIIIIIIJ)I
        'Download(JIIIIIIIIIJ)I': (_cls, h, level, x, y, z, w, height, depth, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, false, 0, level, x, y, z, w, height, depth, pitch, address) : D3DERR_INVALIDCALL;
        },
        'LockBox(IIIIIIIILjagdx/PixelBuffer;)I': (self: object, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, flags: number, out: object | null) => {
            const t = texture(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            return t === null || lock === null ? D3DERR_INVALIDCALL : t.device.lockTexture(t, 0, level, x, y, z, width, height, depth, flags, lock);
        },
        'UnlockBox(I)Z': (self: object, level: number) => {
            const t = texture(self);
            return t !== null && t.device.unlockTexture(t, 0, level);
        },
    },
};

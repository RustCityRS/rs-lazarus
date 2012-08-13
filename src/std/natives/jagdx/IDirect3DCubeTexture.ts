// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DCubeTexture.ts into the RuneScape 2
// (rev 731) client (built 2012-08-13), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DCubeTexture: a GL cube map, written a face and level at a time. Direct3D and GL
// order and orient the faces alike.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { texture } from './IDirect3DTexture';
import { D3DERR_INVALIDCALL, type LockBufferStruct, type TextureResource } from './resources';

export const IDirect3DCubeTexture: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DCubeTexture copies the requested region using the caller's byte pitch.
        // 742 jagdx.IDirect3DCubeTexture.Upload(JIIIIIIIIJ)I
        'Upload(JIIIIIIIIJ)I': (_cls, h, face, level, x, y, w, height, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, true, face, level, x, y, 0, w, height, 1, pitch, address) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DCubeTexture.Download(JIIIIIIIIJ)I
        'Download(JIIIIIIIIJ)I': (_cls, h, face, level, x, y, w, height, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, false, face, level, x, y, 0, w, height, 1, pitch, address) : D3DERR_INVALIDCALL;
        },
        'LockRect(IIIIIIILjagdx/PixelBuffer;)I': (self: object, face: number, level: number, x: number, y: number, width: number, height: number, flags: number, out: object | null) => {
            const t = texture(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            return t === null || lock === null ? D3DERR_INVALIDCALL : t.device.lockTexture(t, face, level, x, y, 0, width, height, 1, flags, lock);
        },
        'UnlockRect(II)Z': (self: object, face: number, level: number) => {
            const t = texture(self);
            return t !== null && t.device.unlockTexture(t, face, level);
        },
    },
};

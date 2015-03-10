// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DTexture.ts into the RuneScape 3 (rev
// 839) client (built 2015-03-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DTexture: a 2D GL texture, written by locking a rectangle of a level.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { D3DERR_INVALIDCALL, type LockBufferStruct, type TextureResource } from './resources';

export function texture(self: object | null): TextureResource | null {
    return peers.nativeOf<TextureResource>(self);
}

export const IDirect3DTexture: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DTexture copies the requested region using the caller's byte pitch.
        // 742 jagdx.IDirect3DTexture.Upload(JIIIIIIIJ)I
        'Upload(JIIIIIIIJ)I': (_cls, h, level, x, y, w, height, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, true, 0, level, x, y, 0, w, height, 1, pitch, address) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DTexture.Download(JIIIIIIIJ)I
        'Download(JIIIIIIIJ)I': (_cls, h, level, x, y, w, height, pitch, _flags, address) => {
            const t = peers.peerObject<TextureResource>(h);
            return t ? t.device.transferTexture(t, false, 0, level, x, y, 0, w, height, 1, pitch, address) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DTexture.GetSurfaceLevel(JI)J.
        'GetSurfaceLevel(JI)J': (_cls, h, level) => peers.peerObject<TextureResource>(h)?.device.surfaceLevel(h, level) ?? 0n,
        'LockRect(IIIIIILjagdx/PixelBuffer;)I': (self: object, level: number, x: number, y: number, width: number, height: number, flags: number, out: object | null) => {
            const t = texture(self);
            const lock = peers.nativeOf<LockBufferStruct>(out);
            return t === null || lock === null ? D3DERR_INVALIDCALL : t.device.lockTexture(t, 0, level, x, y, 0, width, height, 1, flags, lock);
        },
        'UnlockRect(I)Z': (self: object, level: number) => {
            const t = texture(self);
            return t !== null && t.device.unlockTexture(t, 0, level);
        },
    },
};

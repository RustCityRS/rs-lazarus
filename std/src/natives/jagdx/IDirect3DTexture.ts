// jagdx.IDirect3DTexture: a 2D GL texture, written by locking a rectangle of a level.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { D3DERR_INVALIDCALL, type LockBufferStruct, type TextureResource } from './resources';

export function texture(self: object | null): TextureResource | null {
    return peers.nativeOf<TextureResource>(self);
}

export const IDirect3DTexture: ScriptClass = {
    natives: {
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

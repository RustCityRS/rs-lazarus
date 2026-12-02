// jagdx.IDirect3DVolumeTexture: a 3D GL texture, written by locking a box of a level.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { texture } from './IDirect3DTexture';
import { D3DERR_INVALIDCALL, type LockBufferStruct } from './resources';

export const IDirect3DVolumeTexture: ScriptClass = {
    natives: {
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

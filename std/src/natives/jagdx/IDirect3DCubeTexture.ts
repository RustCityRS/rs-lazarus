// jagdx.IDirect3DCubeTexture: a GL cube map, written a face and level at a time. Direct3D and GL
// order and orient the faces alike.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { texture } from './IDirect3DTexture';
import { D3DERR_INVALIDCALL, type LockBufferStruct } from './resources';

export const IDirect3DCubeTexture: ScriptClass = {
    natives: {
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

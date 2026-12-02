// jagdx.IDirect3DSwapChain: the device's one swap chain, whose Present shows the canvas.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { D3D_OK, D3DERR_INVALIDCALL, SurfaceResource, type SwapChainResource } from './resources';

export const IDirect3DSwapChain: ScriptClass = {
    natives: {
        'Present(I)I': (self: object, _flags: number) => {
            const chain = peers.nativeOf<SwapChainResource>(self);
            return chain === null ? D3DERR_INVALIDCALL : chain.device.present();
        },
        '_GetBackBuffer(IILjagdx/IDirect3DSurface;)I': (self: object, _index: number, _type: number, out: object) => {
            const chain = peers.nativeOf<SwapChainResource>(self);
            if (chain === null) return D3DERR_INVALIDCALL;
            const [width, height] = chain.device.windowSize();
            peers.attachPeer(out, new SurfaceResource('window', width, height));
            return D3D_OK;
        },
    },
};

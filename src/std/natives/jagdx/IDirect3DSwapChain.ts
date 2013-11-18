// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DSwapChain.ts into the RuneScape 3
// (rev 786) client (built 2013-11-18), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DSwapChain: the device's implicit and additional presentation chains.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { SurfaceKind, D3D_OK, D3DERR_INVALIDCALL, SurfaceResource, type SwapChainResource } from './resources';

export const IDirect3DSwapChain: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DSwapChain.GetBackBuffer returns a referenced IDirect3DSurface9 pointer.
        // 742 jagdx.IDirect3DSwapChain.GetBackBuffer(JII)J
        'GetBackBuffer(JII)J': (_cls, h, index, type) => index === 0 && type === 0 ? peers.peerObject<SwapChainResource>(h)?.getBackBuffer() ?? 0n : 0n,
        'Present(I)I': (self: object, _flags: number) => {
            const chain = peers.nativeOf<SwapChainResource>(self);
            return chain === null ? D3DERR_INVALIDCALL : chain.present();
        },
        '_GetBackBuffer(IILjagdx/IDirect3DSurface;)I': (self: object, _index: number, _type: number, out: object) => {
            const chain = peers.nativeOf<SwapChainResource>(self);
            if (chain === null) return D3DERR_INVALIDCALL;
            const [width, height] = chain.device.windowSize();
            peers.attachPeer(out, new SurfaceResource(SurfaceKind.Window, width, height));
            return D3D_OK;
        },
    },
};

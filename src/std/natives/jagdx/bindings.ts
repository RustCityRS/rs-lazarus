// Copied by rs-lazarus from its std/src/natives/jagdx/bindings.ts into the RuneScape 2 (rev 728)
// client (built 2012-07-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx: Jagex's Direct3D 9 binding, implemented in TypeScript over the WebGPU GL driver
// (Direct3DDevice.ts), one module per class whose natives it provides. Shaders from the client's cache
// run translated to WGSL (gpu/dx/Direct3DShader.ts).

import { type ScriptClass, type ScriptNative } from '../../jvm/jni';
import * as peers from '../peers';
import { D3DLIGHT } from './D3DLIGHT';
import { GeometryBuffer } from './GeometryBuffer';
import { IDirect3D } from './IDirect3D';
import { IDirect3DCubeTexture } from './IDirect3DCubeTexture';
import { IDirect3DDevice } from './IDirect3DDevice';
import { IDirect3DEventQuery } from './IDirect3DEventQuery';
import { IDirect3DIndexBuffer } from './IDirect3DIndexBuffer';
import { IDirect3DSurface } from './IDirect3DSurface';
import { IDirect3DSwapChain } from './IDirect3DSwapChain';
import { IDirect3DTexture } from './IDirect3DTexture';
import { IDirect3DVertexBuffer } from './IDirect3DVertexBuffer';
import { IDirect3DVolumeTexture } from './IDirect3DVolumeTexture';
import { PixelBuffer } from './PixelBuffer';
import { VertexElementCollection } from './VertexElementCollection';

/** The number of parameters in a method descriptor. */
function arity(descriptor: string): number {
    let n = 0;
    for (let i = 1; descriptor[i] !== ')'; i++) {
        while (descriptor[i] === '[') i++;
        if (descriptor[i] === 'L') i = descriptor.indexOf(';', i);
        n++;
    }
    return n;
}

/** A 742 static native (the handle first) as a call of the peer-based native with `n` more arguments, without rest arguments. */
function forwarder(native: ScriptNative, n: number): ScriptNative {
    switch (n) {
        case 0:
            return (_cls, h) => native(h);
        case 1:
            return (_cls, h, a) => native(h, a);
        case 2:
            return (_cls, h, a, b) => native(h, a, b);
        case 3:
            return (_cls, h, a, b, c) => native(h, a, b, c);
        case 4:
            return (_cls, h, a, b, c, d) => native(h, a, b, c, d);
        case 5:
            return (_cls, h, a, b, c, d, e) => native(h, a, b, c, d, e);
        case 6:
            return (_cls, h, a, b, c, d, e, f) => native(h, a, b, c, d, e, f);
        default:
            return (_cls, h, ...args) => native(h, ...args);
    }
}

/**
 * 742 moved the native receiver to an explicit first long. Earlier clients pass a jaclib peer.
 * Natives 742 calls every draw have `(J...)` entries of their own; the rest forward here.
 */
function handleReceiver(binding: ScriptClass): ScriptClass {
    return {
        natives: binding.natives,
        // Maps a 742 static jagdx JNI descriptor to its peer-based native implementation.
        resolve(name, descriptor) {
            if (!descriptor.startsWith('(J')) return null;
            const instance = '(' + descriptor.slice(2);
            const native = binding.natives[name + instance] ?? binding.natives['_' + name + instance];
            return native ? forwarder(native, arity(instance)) : null;
        },
    };
}

/** The peer and handle ABIs exported by jagdx.dll and used for Direct3D worker replay. */
export const jagdxBindings: Record<string, ScriptClass> = {
    // 742 jagdx.IUnknown.AddRef/Release return the remaining ULONG reference count.
    'jagdx/IUnknown': { natives: {
        // 742 jagdx.IUnknown.AddRef(J)I
        'AddRef(J)I': (_cls, handle) => Number(peers.addRef(handle)),
        // 742 jagdx.IUnknown.Release(J)I
        'Release(J)I': (_cls, handle) => Number(peers.release(handle)),
    } },
    'jagdx/D3DLIGHT': handleReceiver(D3DLIGHT),
    'jagdx/GeometryBuffer': GeometryBuffer,
    'jagdx/IDirect3D': handleReceiver(IDirect3D),
    'jagdx/IDirect3DCubeTexture': IDirect3DCubeTexture,
    'jagdx/IDirect3DDevice': handleReceiver(IDirect3DDevice),
    'jagdx/IDirect3DEventQuery': handleReceiver(IDirect3DEventQuery),
    'jagdx/IDirect3DIndexBuffer': IDirect3DIndexBuffer,
    'jagdx/IDirect3DSurface': IDirect3DSurface,
    'jagdx/IDirect3DSwapChain': handleReceiver(IDirect3DSwapChain),
    'jagdx/IDirect3DTexture': IDirect3DTexture,
    'jagdx/IDirect3DVertexBuffer': IDirect3DVertexBuffer,
    'jagdx/IDirect3DVolumeTexture': IDirect3DVolumeTexture,
    'jagdx/PixelBuffer': PixelBuffer,
    'jagdx/VertexElementCollection': VertexElementCollection,
};

/** Links one jagdx JNI method using the same lookup order as JniMethod. */
export function jagdxNative(owner: string, name: string, descriptor: string): ScriptNative {
    const binding = jagdxBindings[owner];
    const native = binding?.natives[name + descriptor] ?? binding?.resolve?.(name, descriptor);
    if (!native) throw new Error('Missing jagdx native ' + owner + '.' + name + descriptor);
    return native;
}

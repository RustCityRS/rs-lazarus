// jagdx: Jagex's Direct3D 9 binding, implemented in TypeScript over the WebGPU GL driver
// (Direct3DDevice.ts), one module per class whose natives it provides. Shaders from the client's cache
// run translated to WGSL (gpu/Direct3DShader.ts).

import { ensureWebGpuDevice } from '../../gpu';
import { registerScriptLibrary } from '../../jvm/jni';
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

export const JagdxLibrary = {
    /**
     * Makes `jagdx.dll` loadable, acquiring the page's WebGPU device first. Without one the library still
     * loads, and IDirect3D._Direct3DCreate fails, which the client takes as "no Direct3D".
     */
    async load(): Promise<boolean> {
        await ensureWebGpuDevice();
        registerScriptLibrary('jagdx', {
            'jagdx/D3DLIGHT': D3DLIGHT,
            'jagdx/GeometryBuffer': GeometryBuffer,
            'jagdx/IDirect3D': IDirect3D,
            'jagdx/IDirect3DCubeTexture': IDirect3DCubeTexture,
            'jagdx/IDirect3DDevice': IDirect3DDevice,
            'jagdx/IDirect3DEventQuery': IDirect3DEventQuery,
            'jagdx/IDirect3DIndexBuffer': IDirect3DIndexBuffer,
            'jagdx/IDirect3DSurface': IDirect3DSurface,
            'jagdx/IDirect3DSwapChain': IDirect3DSwapChain,
            'jagdx/IDirect3DTexture': IDirect3DTexture,
            'jagdx/IDirect3DVertexBuffer': IDirect3DVertexBuffer,
            'jagdx/IDirect3DVolumeTexture': IDirect3DVolumeTexture,
            'jagdx/PixelBuffer': PixelBuffer,
            'jagdx/VertexElementCollection': VertexElementCollection,
        });
        return true;
    },
};

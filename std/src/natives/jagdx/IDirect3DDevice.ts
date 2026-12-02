// jagdx.IDirect3DDevice: the device's natives, over Direct3DDevice.

import { Direct3DShaderError, translateDirect3DShader } from '../../gpu/Direct3DShader';
import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import Direct3DDevice from './Direct3DDevice';
import { fillBackBufferSize } from './IDirect3D';
import { geometry } from './IDirect3DVertexBuffer';
import { texture } from './IDirect3DTexture';
import {
    D3D_OK,
    D3DERR_INVALIDCALL,
    DeclarationResource,
    type ElementListStruct,
    type LightStruct,
    QueryResource,
    ShaderResource,
    SurfaceResource,
    SwapChainResource,
    type TextureKind,
} from './resources';

function device(self: object): Direct3DDevice {
    const value = peers.nativeOf<Direct3DDevice>(self);
    if (value === null) throw new Error('IllegalStateException: jagdx device released');
    return value;
}

function attach(out: object | null, resource: peers.NativeObject | null): number {
    if (out === null || resource === null) return D3DERR_INVALIDCALL;
    peers.attachPeer(out, resource);
    return D3D_OK;
}

function createShader(bytecode: Int8Array | null, out: object | null, stage: 'vertex' | 'pixel'): number {
    if (bytecode === null) return D3DERR_INVALIDCALL;
    try {
        const shader = translateDirect3DShader(new Uint8Array(bytecode.buffer, bytecode.byteOffset, bytecode.length));
        if (shader.stage !== stage) return D3DERR_INVALIDCALL;
        return attach(out, new ShaderResource(shader));
    } catch (e) {
        if (!(e instanceof Direct3DShaderError)) throw e;
        console.warn('[jagdx] ' + stage + ' shader not supported: ' + e.message);
        return D3DERR_INVALIDCALL;
    }
}

function createTexture(self: object, kind: TextureKind, width: number, height: number, depth: number, levels: number, usage: number, format: number, out: object | null): number {
    return attach(out, device(self).createTexture(kind, width, height, depth, levels, usage, format));
}

export const IDirect3DDevice: ScriptClass = {
    natives: {
        // Scenes need no bracketing: GL draws whenever it is current.
        'BeginScene()I': () => D3D_OK,
        'EndScene()I': () => D3D_OK,
        'TestCooperativeLevel()I': () => D3D_OK,
        'Reset(Ljagdx/D3DPRESENT_PARAMETERS;)I': (self: object, params: object | null) => {
            const d = device(self);
            d.reset();
            if (params !== null) fillBackBufferSize(d, params);
            return D3D_OK;
        },

        'SetRenderState(II)I': (self: object, state: number, value: number) => device(self).setRenderState(state, value),
        'SetRenderStateb(IZ)I': (self: object, state: number, value: boolean) => device(self).setRenderState(state, value ? 1 : 0),
        'SetRenderStatef(IF)I': (self: object, state: number, value: number) => device(self).setRenderStateFloat(state, value),
        'SetTextureStageState(III)I': (self: object, stage: number, type: number, value: number) => device(self).setTextureStageState(stage, type, value),
        'SetSamplerState(III)I': (self: object, sampler: number, type: number, value: number) => device(self).setSamplerState(sampler, type, value),
        'SetTexture(ILjagdx/IDirect3DBaseTexture;)I': (self: object, stage: number, t: object | null) => device(self).setTexture(stage, texture(t)),
        'SetTransform(I[F)I': (self: object, state: number, matrix: Float32Array | null) => (matrix === null ? D3DERR_INVALIDCALL : device(self).setTransform(state, matrix)),
        'SetLight(ILjagdx/D3DLIGHT;)I': (self: object, index: number, light: object | null) => {
            const value = peers.nativeOf<LightStruct>(light);
            return value === null ? D3DERR_INVALIDCALL : device(self).setLight(index, value);
        },
        'LightEnable(IZ)Z': (self: object, index: number, enabled: boolean) => device(self).lightEnable(index, enabled),
        'SetViewport(IIIIFF)I': (self: object, x: number, y: number, width: number, height: number, _minZ: number, _maxZ: number) => device(self).setViewport(x, y, width, height),
        'SetScissorRect(IIII)I': (self: object, left: number, top: number, right: number, bottom: number) => device(self).setScissorRect(left, top, right, bottom),

        'SetStreamSource(ILjagdx/IDirect3DVertexBuffer;II)I': (self: object, stream: number, buffer: object | null, offset: number, stride: number) => device(self).setStreamSource(stream, geometry(buffer), offset, stride),
        'SetIndices(Ljagdx/IDirect3DIndexBuffer;)I': (self: object, buffer: object | null) => device(self).setIndices(geometry(buffer)),
        'SetVertexDeclaration(Ljagdx/IDirect3DVertexDeclaration;)I': (self: object, declaration: object | null) => device(self).setVertexDeclaration(peers.nativeOf<DeclarationResource>(declaration)),
        'SetFVF(I)I': (self: object, fvf: number) => device(self).setFVF(fvf),
        'SetVertexShader(Ljagdx/IDirect3DVertexShader;)I': (self: object, shader: object | null) => device(self).setVertexShader(peers.nativeOf<ShaderResource>(shader)),
        'SetPixelShader(Ljagdx/IDirect3DPixelShader;)I': (self: object, shader: object | null) => device(self).setPixelShader(peers.nativeOf<ShaderResource>(shader)),
        'SetVertexShaderConstantF(I[FI)I': (self: object, start: number, values: Float32Array | null, count: number) => (values === null ? D3DERR_INVALIDCALL : device(self).setShaderConstants(false, start, values, count)),
        'SetPixelShaderConstantF(I[FI)I': (self: object, start: number, values: Float32Array | null, count: number) => (values === null ? D3DERR_INVALIDCALL : device(self).setShaderConstants(true, start, values, count)),

        'Clear(IIFI)I': (self: object, flags: number, color: number, z: number, _stencil: number) => device(self).clear(flags, color, z),
        'DrawPrimitive(III)I': (self: object, type: number, first: number, primitives: number) => device(self).drawPrimitive(type, first, primitives),
        'DrawIndexedPrimitive(IIIIII)I': (self: object, type: number, baseVertex: number, _minIndex: number, _vertices: number, firstIndex: number, primitives: number) =>
            device(self).drawIndexedPrimitive(type, baseVertex, firstIndex, primitives),
        'StretchRect(Ljagdx/IDirect3DSurface;IIIILjagdx/IDirect3DSurface;IIIII)I': (
            self: object,
            src: object | null,
            sx: number,
            sy: number,
            sw: number,
            sh: number,
            dst: object | null,
            dx: number,
            dy: number,
            dw: number,
            dh: number,
            _filter: number
        ) => {
            const from = peers.nativeOf<SurfaceResource>(src);
            const to = peers.nativeOf<SurfaceResource>(dst);
            return from === null || to === null ? D3DERR_INVALIDCALL : device(self).stretchRect(from, sx, sy, sw, sh, to, dx, dy, dw, dh);
        },

        '_CreateVertexBuffer(IIIILjagdx/IDirect3DVertexBuffer;)I': (self: object, length: number, usage: number, _fvf: number, _pool: number, out: object | null) => attach(out, device(self).createBuffer(length, usage, 0)),
        '_CreateIndexBuffer(IIIILjagdx/IDirect3DIndexBuffer;)I': (self: object, length: number, usage: number, format: number, _pool: number, out: object | null) =>
            format === 101 || format === 102 ? attach(out, device(self).createBuffer(length, usage, format === 101 ? 2 : 4)) : D3DERR_INVALIDCALL,
        '_CreateTexture(IIIIIILjagdx/IDirect3DTexture;)I': (self: object, width: number, height: number, levels: number, usage: number, format: number, _pool: number, out: object | null) =>
            createTexture(self, '2d', width, height, 1, levels, usage, format, out),
        '_CreateCubeTexture(IIIIILjagdx/IDirect3DCubeTexture;)I': (self: object, edge: number, levels: number, usage: number, format: number, _pool: number, out: object | null) =>
            createTexture(self, 'cube', edge, edge, 1, levels, usage, format, out),
        '_CreateVolumeTexture(IIIIIIILjagdx/IDirect3DVolumeTexture;)I': (self: object, width: number, height: number, depth: number, levels: number, usage: number, format: number, _pool: number, out: object | null) =>
            createTexture(self, '3d', width, height, depth, levels, usage, format, out),
        '_CreateVertexDeclaration(Ljagdx/VertexElementCollection;Ljagdx/IDirect3DVertexDeclaration;)I': (_self: object, elements: object | null, out: object | null) => {
            const list = peers.nativeOf<ElementListStruct>(elements);
            return list === null ? D3DERR_INVALIDCALL : attach(out, new DeclarationResource(list.elements.slice()));
        },
        '_CreateVertexShader([BLjagdx/IDirect3DVertexShader;)I': (_self: object, bytecode: Int8Array | null, out: object | null) => createShader(bytecode, out, 'vertex'),
        '_CreatePixelShader([BLjagdx/IDirect3DPixelShader;)I': (_self: object, bytecode: Int8Array | null, out: object | null) => createShader(bytecode, out, 'pixel'),
        '_CreateRenderTarget(IIIIIZLjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _samples: number, _quality: number, _lockable: boolean, out: object | null) =>
            attach(out, new SurfaceResource('memory', width, height)),
        '_CreateOffscreenPlainSurface(IIIILjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _pool: number, out: object | null) =>
            attach(out, new SurfaceResource('memory', width, height)),
        '_CreateDepthStencilSurface(IIIIIZLjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _samples: number, _quality: number, _discard: boolean, out: object | null) =>
            attach(out, new SurfaceResource('depth', width, height)),
        '_CreateEventQuery(Ljagdx/IDirect3DEventQuery;)I': (_self: object, out: object | null) => attach(out, new QueryResource()),

        '_GetSwapChain(ILjagdx/IDirect3DSwapChain;)I': (self: object, index: number, out: object | null) => (index === 0 ? attach(out, new SwapChainResource(device(self))) : D3DERR_INVALIDCALL),
        '_GetBackBuffer(IIILjagdx/IDirect3DSurface;)I': (self: object, _swapChain: number, _index: number, _type: number, out: object | null) => {
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource('window', width, height));
        },
        '_GetRenderTarget(ILjagdx/IDirect3DSurface;)I': (self: object, index: number, out: object | null) => {
            if (index !== 0) return D3DERR_INVALIDCALL;
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource('window', width, height));
        },
        '_GetDepthStencilSurface(Ljagdx/IDirect3DSurface;)I': (self: object, out: object | null) => {
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource('depth', width, height));
        },
    },
};

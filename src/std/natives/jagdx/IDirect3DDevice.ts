// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DDevice.ts into the RuneScape 2 (rev
// 718) client (built 2012-05-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DDevice: the device's natives, over Direct3DDevice.

import { ShaderStage } from '../../gpu/TranslatedProgram';
import { Direct3DShaderError, translateDirect3DShader } from '../../gpu/dx/Direct3DShader';
import { jniGetField, type ScriptClass } from '../../jvm/jni';
import * as memory from '../memory';
import * as peers from '../peers';
import Direct3DDevice from './Direct3DDevice';
import { fillBackBufferSize } from './IDirect3D';
import { geometry } from './IDirect3DVertexBuffer';
import { texture } from './IDirect3DTexture';
import {
    SurfaceKind,
    D3D_OK,
    D3DERR_INVALIDCALL,
    DeclarationResource,
    type ElementListStruct,
    type LightStruct,
    type VertexElement,
    type GeometryResource,
    type TextureResource,
    QueryResource,
    ShaderResource,
    SurfaceResource,
    SwapChainResource,
    TextureKind,
} from './resources';

// 742 names the device by its handle on every call: the last one looked up.
let lastHandle = 0n;
let lastDevice: Direct3DDevice | null = null;

/** The device behind a 647 jaclib peer or a 742 handle. */
function device(self: object | bigint): Direct3DDevice {
    if (self === lastHandle && lastDevice !== null && lastDevice.gone !== true) return lastDevice;
    const value = peers.nativeOf<Direct3DDevice>(self);
    if (value === null) throw new Error('IllegalStateException: jagdx device released');
    if (typeof self === 'bigint') {
        lastHandle = self;
        lastDevice = value;
    }
    return value;
}

function attach(out: object | null, resource: peers.NativeObject | null): number {
    if (out === null || resource === null) return D3DERR_INVALIDCALL;
    peers.attachPeer(out, resource);
    return D3D_OK;
}

/** IDirect3DDevice9::CreateVertexShader and CreatePixelShader decode the cache bytecode. */
export function createShader(bytecode: Int8Array | null, stage: ShaderStage): ShaderResource | null {
    if (bytecode === null) return null;
    try {
        const shader = translateDirect3DShader(new Uint8Array(bytecode.buffer, bytecode.byteOffset, bytecode.length));
        return shader.stage === stage ? new ShaderResource(shader) : null;
    } catch (e) {
        if (!(e instanceof Direct3DShaderError)) throw e;
        console.warn('[jagdx] ' + stage + ' shader not supported: ' + e.message);
        return null;
    }
}

/** 647 jagdx.IDirect3DDevice._CreateTexture, _CreateCubeTexture and _CreateVolumeTexture fill an output peer. */
function createTexture(self: object, kind: TextureKind, width: number, height: number, depth: number, levels: number, usage: number, format: number, pool: number, out: object | null): number {
    return attach(out, device(self).createTexture(kind, width, height, depth, levels, usage, format, pool));
}

/** 742 jagdx returns a COM interface pointer, with zero denoting a failed creation. */
function handle(resource: peers.NativeObject | null): bigint {
    return resource === null ? 0n : peers.createPeer(resource);
}

/** IDirect3DDevice9::CreateVertexDeclaration reads D3DVERTEXELEMENT9 until D3DDECL_END. */
export function declarationElements(bytes: Uint8Array): VertexElement[] | null {
    const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
    const elements: VertexElement[] = [];
    for (let at = 0; at + 8 <= bytes.length && elements.length <= 64; at += 8) {
        const stream = data.getUint16(at, true);
        const type = bytes[at + 4];
        if (stream === 255 && type === 17) return elements;
        if (stream >= 16 || type >= 17) return null;
        elements.push({ stream, offset: data.getUint16(at + 2, true), type, method: bytes[at + 5], usage: bytes[at + 6], usageIndex: bytes[at + 7] });
    }
    return null;
}

/** IDirect3DDevice9::Set{Pixel,Vertex}ShaderConstantF reads four little-endian floats per register. */
function constants(device: Direct3DDevice, pixel: boolean, start: number, address: bigint, count: number): number {
    if (count < 0 || !memory.owns(Number(address), count * 16)) return D3DERR_INVALIDCALL;
    const bytes = memory.view(address, count * 16);
    const aligned = bytes.byteOffset % 4 === 0 ? bytes : bytes.slice();
    return device.setShaderConstants(pixel, start, new Float32Array(aligned.buffer, aligned.byteOffset, count * 4), count);
}

export const IDirect3DDevice: ScriptClass = {
    natives: {
        // 742 jagdx.IDirect3DDevice. COM resources are Java longs and transfer buffers are addresses.
        // 742 jagdx.IDirect3DDevice.Destroy(J)V
        'Destroy(J)V': (_cls, h) => peers.release(h),
        // 742 jagdx.IDirect3DDevice.CreateVertexBuffer(JIIII)J
        'CreateVertexBuffer(JIIII)J': (_cls, h, size, usage) => handle(device(h).createBuffer(size, usage, 0)),
        // 742 jagdx.IDirect3DDevice.CreateIndexBuffer(JIIII)J
        'CreateIndexBuffer(JIIII)J': (_cls, h, size, usage, format) => format === 101 || format === 102 ? handle(device(h).createBuffer(size, usage, format === 101 ? 2 : 4)) : 0n,
        // 742 jagdx.IDirect3DDevice.CreateVertexDeclaration(JJ)J
        'CreateVertexDeclaration(JJ)J': (_cls, _h, address) => {
            const elements = address && declarationElements(memory.tail(address));
            return elements ? handle(new DeclarationResource(elements)) : 0n;
        },
        // 742 jagdx.IDirect3DDevice.SetStreamSource(JIJII)I
        'SetStreamSource(JIJII)I': (_cls, h, stream, buffer, offset, stride) => device(h).setStreamSource(stream, peers.peerObject<GeometryResource>(buffer), offset, stride),
        // 742 jagdx.IDirect3DDevice.SetIndices(JJ)I
        'SetIndices(JJ)I': (_cls, h, buffer) => device(h).setIndices(peers.peerObject<GeometryResource>(buffer)),
        // 742 jagdx.IDirect3DDevice.SetVertexDeclaration(JJ)I
        'SetVertexDeclaration(JJ)I': (_cls, h, decl) => device(h).setVertexDeclaration(peers.peerObject<DeclarationResource>(decl)),
        // 742 jagdx.IDirect3DDevice.DrawIndexedPrimitiveIB(JJIIIIII)I
        'DrawIndexedPrimitiveIB(JJIIIIII)I': (_cls, h, buffer, type, base, _min, _count, first, primitives) =>
            device(h).drawIndexedPrimitive(type, base, first, primitives, peers.peerObject<GeometryResource>(buffer)),
        // 742 jagdx.IDirect3DDevice.SetTexture(JIJ)I
        'SetTexture(JIJ)I': (_cls, h, stage, tex) => device(h).setTexture(stage, peers.peerObject<TextureResource>(tex)),
        // 742 jagdx.IDirect3DDevice.CreateTexture(JIIIIII)J
        'CreateTexture(JIIIIII)J': (_cls, h, w, ht, levels, usage, format, pool) => handle(device(h).createTexture(TextureKind.TwoD, w, ht, 1, levels, usage, format, pool)),
        // 742 jagdx.IDirect3DDevice.CreateCubeTexture(JIIIII)J
        'CreateCubeTexture(JIIIII)J': (_cls, h, edge, levels, usage, format, pool) => handle(device(h).createTexture(TextureKind.Cube, edge, edge, 1, levels, usage, format, pool)),
        // 742 jagdx.IDirect3DDevice.CreateVolumeTexture(JIIIIIII)J
        'CreateVolumeTexture(JIIIIIII)J': (_cls, h, w, ht, depth, levels, usage, format, pool) => handle(device(h).createTexture(TextureKind.ThreeD, w, ht, depth, levels, usage, format, pool)),
        // 742 jagdx.IDirect3DDevice.CreateVertexShader(J[B)J
        'CreateVertexShader(J[B)J': (_cls, _h, bytes) => handle(createShader(bytes, ShaderStage.Vertex)),
        // 742 jagdx.IDirect3DDevice.CreatePixelShader(J[B)J
        'CreatePixelShader(J[B)J': (_cls, _h, bytes) => handle(createShader(bytes, ShaderStage.Fragment)),
        // 742 jagdx.IDirect3DDevice.SetVertexShader(JJ)I
        'SetVertexShader(JJ)I': (_cls, h, shader) => device(h).setVertexShader(peers.peerObject<ShaderResource>(shader)),
        // 742 jagdx.IDirect3DDevice.SetPixelShader(JJ)I
        'SetPixelShader(JJ)I': (_cls, h, shader) => device(h).setPixelShader(peers.peerObject<ShaderResource>(shader)),
        // 742 jagdx.IDirect3DDevice.SetVertexShaderConstantF(JIJI)I
        'SetVertexShaderConstantF(JIJI)I': (_cls, h, start, address, count) => constants(device(h), false, start, address, count),
        // 742 jagdx.IDirect3DDevice.SetPixelShaderConstantF(JIJI)I
        'SetPixelShaderConstantF(JIJI)I': (_cls, h, start, address, count) => constants(device(h), true, start, address, count),
        // 742 jagdx.IDirect3DDevice.SetLight(JIJ)I
        'SetLight(JIJ)I': (_cls, h, i, light) => {
            const value = peers.peerObject<LightStruct>(light);
            return value ? device(h).setLight(i, value) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DDevice.CreateEventQuery(J)J
        'CreateEventQuery(J)J': () => handle(new QueryResource()),
        // 742 jagdx.IDirect3DDevice.GetSwapChain(JI)J
        'GetSwapChain(JI)J': (_cls, h, index) => index === 0 ? handle(new SwapChainResource(device(h))) : 0n,
        // 742 jagdx.IDirect3DDevice.CreateAdditionalSwapChain(JLjagdx/D3DPRESENT_PARAMETERS;)J
        'CreateAdditionalSwapChain(JLjagdx/D3DPRESENT_PARAMETERS;)J': (_cls, h, params) => {
            if (!params) return 0n;
            const d = device(h);
            fillBackBufferSize(d, params);
            const width = jniGetField<number>(params, 'BackBufferWidth:I'), height = jniGetField<number>(params, 'BackBufferHeight:I');
            const format = jniGetField<number>(params, 'BackBufferFormat:I') || 22, samples = jniGetField<number>(params, 'MultiSampleType:I');
            const backBuffer = d.createSurface(false, width, height, format, samples);
            return backBuffer ? handle(new SwapChainResource(d, backBuffer)) : 0n;
        },
        // 742 jagdx.IDirect3DDevice.GetBackBuffer(JIII)J
        'GetBackBuffer(JIII)J': (_cls, h, chain, index, type) => chain === 0 && index === 0 && type === 0 ? device(h).windowSurface(false) : 0n,
        // 742 jagdx.IDirect3DDevice.UpdateTexture(JJJ)I
        'UpdateTexture(JJJ)I': (_cls, h, from, to) => {
            const source = peers.peerObject<TextureResource>(from), dest = peers.peerObject<TextureResource>(to);
            return source && dest ? device(h).updateTexture(source, dest) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DDevice.GetRenderTarget(JI)J
        'GetRenderTarget(JI)J': (_cls, h, index) => index === 0 ? device(h).getSurface(false) : 0n,
        // 742 jagdx.IDirect3DDevice.GetDepthStencilSurface(J)J
        'GetDepthStencilSurface(J)J': (_cls, h) => device(h).getSurface(true),
        // 742 jagdx.IDirect3DDevice.SetRenderTarget(JIJ)I
        'SetRenderTarget(JIJ)I': (_cls, h, index, surface) => index === 0 ? device(h).setSurface(false, surface) : D3DERR_INVALIDCALL,
        // 742 jagdx.IDirect3DDevice.SetDepthStencilSurface(JJ)I
        'SetDepthStencilSurface(JJ)I': (_cls, h, surface) => device(h).setSurface(true, surface),
        // 742 jagdx.IDirect3DDevice.CreateRenderTarget(JIIIIIZ)J
        'CreateRenderTarget(JIIIIIZ)J': (_cls, h, w, height, format, samples) => device(h).createSurface(false, w, height, format, samples),
        // 742 jagdx.IDirect3DDevice.CreateDepthStencilSurface(JIIIIIZ)J
        'CreateDepthStencilSurface(JIIIIIZ)J': (_cls, h, w, height, format, samples) => device(h).createSurface(true, w, height, format, samples),
        // 742 jagdx.IDirect3DDevice.CreateOffscreenPlainSurface(JIIII)J
        'CreateOffscreenPlainSurface(JIIII)J': (_cls, h, w, height, format) => w > 0 && height > 0 && (format === 21 || format === 22) ? handle(new SurfaceResource(SurfaceKind.Memory, w, height, device(h), 0n, 0, format)) : 0n,
        // 742 jagdx.IDirect3DDevice.StretchRect(JJIIIIJIIIII)I
        'StretchRect(JJIIIIJIIIII)I': (_cls, h, from, x, y, w, height, to, dx, dy, dw, dh, filter) => {
            const src = peers.peerObject<SurfaceResource>(from), dst = peers.peerObject<SurfaceResource>(to);
            return src && dst ? device(h).stretchRect(src, x, y, w, height, dst, dx, dy, dw, dh, filter) : D3DERR_INVALIDCALL;
        },
        // 742 jagdx.IDirect3DDevice.GetRenderTargetData(JJJ)V
        'GetRenderTargetData(JJJ)V': (_cls, h, from, to) => {
            const src = peers.peerObject<SurfaceResource>(from), dst = peers.peerObject<SurfaceResource>(to);
            if (src && dst) device(h).stretchRect(src, 0, 0, src.width, src.height, dst, 0, 0, dst.width, dst.height);
        },
        // 742's per-draw natives, each its own function: the 647 forms below take a jaclib peer.
        // 742 jagdx.IDirect3DDevice.BeginScene(J)I
        'BeginScene(J)I': () => D3D_OK,
        // 742 jagdx.IDirect3DDevice.EndScene(J)I
        'EndScene(J)I': () => D3D_OK,
        // 742 jagdx.IDirect3DDevice.TestCooperativeLevel(J)I
        'TestCooperativeLevel(J)I': () => D3D_OK,
        // 742 jagdx.IDirect3DDevice.SetRenderState(JII)I
        'SetRenderState(JII)I': (_cls, h, state, value) => device(h).setRenderState(state, value),
        // 742 jagdx.IDirect3DDevice.SetRenderStateb(JIZ)I
        'SetRenderStateb(JIZ)I': (_cls, h, state, value) => device(h).setRenderState(state, value ? 1 : 0),
        // 742 jagdx.IDirect3DDevice.SetRenderStatef(JIF)I
        'SetRenderStatef(JIF)I': (_cls, h, state, value) => device(h).setRenderStateFloat(state, value),
        // 742 jagdx.IDirect3DDevice.SetTextureStageState(JIII)I
        'SetTextureStageState(JIII)I': (_cls, h, stage, type, value) => device(h).setTextureStageState(stage, type, value),
        // 742 jagdx.IDirect3DDevice.SetSamplerState(JIII)I
        'SetSamplerState(JIII)I': (_cls, h, sampler, type, value) => device(h).setSamplerState(sampler, type, value),
        // 742 jagdx.IDirect3DDevice.SetTransform(JI[F)I
        'SetTransform(JI[F)I': (_cls, h, state, matrix) => (matrix === null ? D3DERR_INVALIDCALL : device(h).setTransform(state, matrix)),
        // 742 jagdx.IDirect3DDevice.LightEnable(JIZ)Z
        'LightEnable(JIZ)Z': (_cls, h, index, enabled) => device(h).lightEnable(index, enabled),
        // 742 jagdx.IDirect3DDevice.SetViewport(JIIIIFF)I
        'SetViewport(JIIIIFF)I': (_cls, h, x, y, width, height) => device(h).setViewport(x, y, width, height),
        // 742 jagdx.IDirect3DDevice.SetScissorRect(JIIII)I
        'SetScissorRect(JIIII)I': (_cls, h, left, top, right, bottom) => device(h).setScissorRect(left, top, right, bottom),
        // 742 jagdx.IDirect3DDevice.Clear(JIIFI)I
        'Clear(JIIFI)I': (_cls, h, flags, color, z) => device(h).clear(flags, color, z),
        // 742 jagdx.IDirect3DDevice.DrawPrimitive(JIII)I
        'DrawPrimitive(JIII)I': (_cls, h, type, first, primitives) => device(h).drawPrimitive(type, first, primitives),
        // 742 jagdx.IDirect3DDevice.DrawIndexedPrimitive(JIIIIII)I
        'DrawIndexedPrimitive(JIIIIII)I': (_cls, h, type, baseVertex, _minIndex, _vertices, firstIndex, primitives) =>
            device(h).drawIndexedPrimitive(type, baseVertex, firstIndex, primitives),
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
        '_CreateTexture(IIIIIILjagdx/IDirect3DTexture;)I': (self: object, width: number, height: number, levels: number, usage: number, format: number, pool: number, out: object | null) =>
            createTexture(self, TextureKind.TwoD, width, height, 1, levels, usage, format, pool, out),
        '_CreateCubeTexture(IIIIILjagdx/IDirect3DCubeTexture;)I': (self: object, edge: number, levels: number, usage: number, format: number, pool: number, out: object | null) =>
            createTexture(self, TextureKind.Cube, edge, edge, 1, levels, usage, format, pool, out),
        '_CreateVolumeTexture(IIIIIIILjagdx/IDirect3DVolumeTexture;)I': (self: object, width: number, height: number, depth: number, levels: number, usage: number, format: number, pool: number, out: object | null) =>
            createTexture(self, TextureKind.ThreeD, width, height, depth, levels, usage, format, pool, out),
        '_CreateVertexDeclaration(Ljagdx/VertexElementCollection;Ljagdx/IDirect3DVertexDeclaration;)I': (_self: object, elements: object | null, out: object | null) => {
            const list = peers.nativeOf<ElementListStruct>(elements);
            return list === null ? D3DERR_INVALIDCALL : attach(out, new DeclarationResource(list.elements.slice()));
        },
        '_CreateVertexShader([BLjagdx/IDirect3DVertexShader;)I': (_self: object, bytecode: Int8Array | null, out: object | null) => attach(out, createShader(bytecode, ShaderStage.Vertex)),
        '_CreatePixelShader([BLjagdx/IDirect3DPixelShader;)I': (_self: object, bytecode: Int8Array | null, out: object | null) => attach(out, createShader(bytecode, ShaderStage.Fragment)),
        '_CreateRenderTarget(IIIIIZLjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _samples: number, _quality: number, _lockable: boolean, out: object | null) =>
            attach(out, new SurfaceResource(SurfaceKind.Memory, width, height)),
        '_CreateOffscreenPlainSurface(IIIILjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _pool: number, out: object | null) =>
            attach(out, new SurfaceResource(SurfaceKind.Memory, width, height)),
        '_CreateDepthStencilSurface(IIIIIZLjagdx/IDirect3DSurface;)I': (_self: object, width: number, height: number, _format: number, _samples: number, _quality: number, _discard: boolean, out: object | null) =>
            attach(out, new SurfaceResource(SurfaceKind.Depth, width, height)),
        '_CreateEventQuery(Ljagdx/IDirect3DEventQuery;)I': (_self: object, out: object | null) => attach(out, new QueryResource()),

        '_GetSwapChain(ILjagdx/IDirect3DSwapChain;)I': (self: object, index: number, out: object | null) => (index === 0 ? attach(out, new SwapChainResource(device(self))) : D3DERR_INVALIDCALL),
        '_GetBackBuffer(IIILjagdx/IDirect3DSurface;)I': (self: object, _swapChain: number, _index: number, _type: number, out: object | null) => {
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource(SurfaceKind.Window, width, height));
        },
        '_GetRenderTarget(ILjagdx/IDirect3DSurface;)I': (self: object, index: number, out: object | null) => {
            if (index !== 0) return D3DERR_INVALIDCALL;
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource(SurfaceKind.Window, width, height));
        },
        '_GetDepthStencilSurface(Ljagdx/IDirect3DSurface;)I': (self: object, out: object | null) => {
            const [width, height] = device(self).windowSize();
            return attach(out, new SurfaceResource(SurfaceKind.Depth, width, height));
        },
    },
};

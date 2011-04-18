// Copied by rs-lazarus from its std/src/natives/jagdx/resources.ts into the RuneScape 2 (rev 644)
// client (built 2011-04-18), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The native objects behind jagdx's peers (natives/peers): Direct3D 9 resources and the plain structs
// the client fills or reads (lights, lock buffers, vertex element lists).

import { SamplerDimension as TextureKind } from '../../gpu/TranslatedProgram';
import type { Direct3DShader } from '../../gpu/dx/Direct3DShader';
import { addRef, peerObject, release, type NativeObject } from '../peers';
import * as memory from '../memory';
import type Direct3DDevice from './Direct3DDevice';

// HRESULTs.
export const D3D_OK = 0;
export const D3DERR_INVALIDCALL = 0x8876086c | 0;
export const D3DERR_DEVICELOST = 0x88760868 | 0;
export const D3DERR_DEVICENOTRESET = 0x88760869 | 0;
export const D3DERR_NOTAVAILABLE = 0x8876087a | 0;
export const E_FAIL = 0x80004005 | 0;

// D3DLOCK flags.
export const D3DLOCK_READONLY = 0x10;
export const D3DLOCK_DISCARD = 0x2000;

// D3DUSAGE flags.
export const D3DUSAGE_DYNAMIC = 0x200;
export const D3DUSAGE_AUTOGENMIPMAP = 0x400;

const GL_ALPHA = 0x1906;
const GL_RGB = 0x1907;
const GL_RGBA = 0x1908;
const GL_LUMINANCE = 0x1909;
const GL_LUMINANCE_ALPHA = 0x190a;
const GL_BGRA = 0x80e1;

/** A D3DFORMAT the device keeps textures in, as GL stores and uploads it. */
export interface TextureFormat {
    readonly d3d: number;
    readonly bytes: number;
    readonly type?: number;
    readonly internal: number;
    readonly format: number;
}

// D3DFMT_A8R8G8B8 and X8R8G8B8 are B, G, R, A bytes in memory; A8L8 is L then A.
const TEXTURE_FORMATS = new Map<number, TextureFormat>([
    [21, { d3d: 21, bytes: 4, internal: GL_RGBA, format: GL_BGRA }],
    [22, { d3d: 22, bytes: 4, internal: GL_RGB, format: GL_BGRA }],
    [113, { d3d: 113, bytes: 8, internal: 0x881a, format: GL_RGBA, type: 0x140b }], // A16B16G16R16F
    [116, { d3d: 116, bytes: 16, internal: 0x8814, format: GL_RGBA, type: 0x1406 }], // A32B32G32R32F
    [28, { d3d: 28, bytes: 1, internal: GL_ALPHA, format: GL_ALPHA }],
    [50, { d3d: 50, bytes: 1, internal: GL_LUMINANCE, format: GL_LUMINANCE }],
    [51, { d3d: 51, bytes: 2, internal: GL_LUMINANCE_ALPHA, format: GL_LUMINANCE_ALPHA }],
]);

export function textureFormat(d3d: number): TextureFormat | null {
    return TEXTURE_FORMATS.get(d3d) ?? null;
}

/** The color formats supported by IDirect3D9::CheckDeviceFormat for D3DUSAGE_RENDERTARGET. */
export function renderTargetFormat(format: number): boolean {
    return format === 21 || format === 22 || format === 113;
}

/** IDirect3DDevice9::StretchRect and surface uploads/downloads require nonempty in-bounds rectangles. */
export function surfaceRectFits(surface: { width: number; height: number }, x: number, y: number, w: number, h: number): boolean {
    return x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= surface.width && y + h <= surface.height;
}

/** A buffer the client locked: native memory it writes, uploaded when it unlocks. */
export interface Lock {
    readonly address: bigint;
    readonly offset: number;
    readonly length: number;
    readonly readOnly: boolean;
}

/** IDirect3DVertexBuffer / IDirect3DIndexBuffer: a GL buffer object. */
export class GeometryResource implements NativeObject {
    refs?: number;
    lock: Lock | null = null;
    /**
     * D3DUSAGE_DYNAMIC: locked every frame, so it keeps one block of native memory the size of the buffer for
     * its locks (Direct3D leaves a discarded lock's contents undefined).
     */
    dynamic = false;
    lockBlock: bigint | null = null;

    constructor(
        readonly device: Direct3DDevice,
        readonly name: number,
        readonly size: number,
        /** Index buffers: 2 or 4. Vertex buffers: 0. */
        readonly indexBytes: number
    ) {
    }

    dispose(): void {
        if (this.lockBlock !== null) {
            memory.free(this.lockBlock);
        } else if (this.lock !== null) {
            memory.free(this.lock.address);
        }
        this.lockBlock = null;
        this.lock = null;
        this.device.deleteBuffer(this);
    }
}

export { TextureKind };

/** IDirect3DDevice9::CreateTexture, CreateCubeTexture and CreateVolumeTexture allocation parameters. */
export function textureDescription(kind: TextureKind, width: number, height: number, depth: number, levels: number, usage: number, d3dFormat: number, pool: number) {
    const format = textureFormat(d3dFormat);
    if (!format || width <= 0 || height <= 0 || depth <= 0 || (kind === TextureKind.Cube && width !== height)) return null;
    const autoMipmap = (usage & D3DUSAGE_AUTOGENMIPMAP) !== 0;
    const chain = 1 + Math.floor(Math.log2(Math.max(width, height, depth)));
    return { kind, width, height, depth, levels: autoMipmap ? 1 : levels === 0 ? chain : Math.min(levels, chain), format, autoMipmap, pool };
}

export type TextureDescription = NonNullable<ReturnType<typeof textureDescription>>;

/** The first source mip copied by IDirect3DDevice9::UpdateTexture, or -1 for incompatible textures. */
export function updateTextureLevel(source: TextureDescription, dest: TextureDescription): number {
    if (source.pool !== 2 || dest.pool !== 0 || source.kind !== dest.kind || source.format !== dest.format || source.autoMipmap && !dest.autoMipmap) return -1;
    let first = 0;
    while (first < source.levels && (Math.max(1, source.width >> first) !== dest.width ||
        Math.max(1, source.height >> first) !== dest.height || Math.max(1, source.depth >> first) !== dest.depth)) first++;
    return first + dest.levels > source.levels || (!dest.autoMipmap && first + dest.levels !== source.levels) ? -1 : first;
}

/** Bounds and byte pitches of 742's jagdx texture Upload and Download calls. */
export function textureTransferBytes(texture: TextureDescription, face: number, level: number, x: number, y: number, z: number,
    width: number, height: number, depth: number, pitch: number): number {
    if (level < 0 || level >= texture.levels || face < 0 || face >= (texture.kind === TextureKind.Cube ? 6 : 1)) return -1;
    const w = Math.max(1, texture.width >> level), h = Math.max(1, texture.height >> level), d = Math.max(1, texture.depth >> level);
    const row = width * texture.format.bytes;
    if (!pitch) pitch = row;
    if (x < 0 || y < 0 || z < 0 || width <= 0 || height <= 0 || depth <= 0 || x + width > w || y + height > h || z + depth > d || pitch < row) return -1;
    return (depth * height - 1) * pitch + row;
}

export interface TextureLock extends Lock {
    x: number;
    y: number;
    z: number;
    width: number;
    height: number;
    depth: number;
}

/** jagdx.IDirect3DTexture/IDirect3DCubeTexture.LockRect and IDirect3DVolumeTexture.LockBox expose a packed PixelBuffer. */
export function lockTextureRegion(texture: TextureDescription, locks: Map<number, TextureLock>, face: number, level: number,
    x: number, y: number, z: number, width: number, height: number, depth: number, flags: number, out: LockBufferStruct): number {
    const key = face * 16 + level;
    if (locks.has(key) || level < 0 || level >= Math.max(1, texture.levels) || face < 0 || face > 5) return D3DERR_INVALIDCALL;
    const w = Math.max(1, texture.width >> level), h = Math.max(1, texture.height >> level), d = Math.max(1, texture.depth >> level);
    if (width <= 0 || height <= 0) [x, y, width, height] = [0, 0, w, h];
    if (depth <= 0) [z, depth] = [0, d];
    if (x < 0 || y < 0 || z < 0 || x + width > w || y + height > h || z + depth > d) return D3DERR_INVALIDCALL;
    const rowPitch = width * texture.format.bytes, slicePitch = rowPitch * height, size = slicePitch * depth;
    const address = memory.allocate(size);
    locks.set(key, { address, offset: 0, length: size, readOnly: (flags & D3DLOCK_READONLY) !== 0, x, y, z, width, height, depth });
    out.set(address, size, rowPitch, slicePitch);
    return D3D_OK;
}

/** jagdx UnlockRect/UnlockBox uploads writable pixels and releases the matching face and mip lock. */
export function unlockTextureRegion(locks: Map<number, TextureLock>, face: number, level: number, upload: (lock: TextureLock) => number): boolean {
    const key = face * 16 + level;
    const lock = locks.get(key);
    if (!lock) return false;
    locks.delete(key);
    try {
        return lock.readOnly || upload(lock) === D3D_OK;
    } finally {
        memory.free(lock.address);
    }
}

/** IDirect3DTexture, IDirect3DCubeTexture, IDirect3DVolumeTexture: a GL texture object. */
export class TextureResource implements NativeObject {
    refs?: number;
    /** Locks by face * 16 + level. */
    readonly locks = new Map<number, TextureLock>();
    /** Whether the GL texture has levels beyond 0 (a mipmapping sampler then uses them). */
    mipmapped: boolean;
    // The sampler parameters last given to the GL texture.
    wrapS = -1;
    wrapT = -1;
    wrapR = -1;
    minFilter = -1;
    magFilter = -1;

    constructor(
        readonly device: Direct3DDevice,
        readonly name: number,
        readonly kind: TextureKind,
        readonly format: TextureFormat,
        readonly width: number,
        readonly height: number,
        readonly depth: number,
        readonly levels: number,
        readonly autoMipmap: boolean,
        readonly pool: number
    ) {
        this.mipmapped = levels > 1;
    }

    dispose(): void {
        for (const lock of this.locks.values()) {
            memory.free(lock.address);
        }
        this.locks.clear();
        this.device.deleteTexture(this);
    }
}

export const enum SurfaceKind {
    Window,
    Depth,
    Memory,
    Target,
}

/** IDirect3DSurface: the back buffer, the depth buffer, or a lockable surface in native memory. */
export class SurfaceResource implements NativeObject {
    refs?: number;
    private memoryAddress = 0n;
    framebuffer = 0;
    renderbuffer = 0;

    constructor(
        readonly kind: SurfaceKind,
        readonly width: number,
        readonly height: number,
        readonly device?: Direct3DDevice,
        readonly textureHandle = 0n,
        readonly level = 0,
        readonly format = 21
    ) {
    }

    /** A memory surface's pixels (B, G, R, A), allocated on first use. */
    address(): bigint {
        if (this.memoryAddress === 0n) {
            this.memoryAddress = memory.allocate(Math.max(1, this.width * this.height * 4));
        }
        return this.memoryAddress;
    }

    dispose(): void {
        this.device?.deleteSurface(this);
        if (this.memoryAddress !== 0n) {
            memory.free(this.memoryAddress);
        }
        this.memoryAddress = 0n;
    }
}

/** IDirect3DVertexShader / IDirect3DPixelShader. */
export class ShaderResource implements NativeObject {
    refs?: number;

    constructor(readonly shader: Direct3DShader) {
    }
}

/** One D3DVERTEXELEMENT9. */
export interface VertexElement {
    readonly stream: number;
    readonly offset: number;
    readonly type: number;
    readonly method: number;
    readonly usage: number;
    readonly usageIndex: number;
}

/** IDirect3DVertexDeclaration. */
export class DeclarationResource implements NativeObject {
    refs?: number;

    constructor(readonly elements: readonly VertexElement[]) {
    }
}

/** IDirect3DSwapChain. */
export class SwapChainResource implements NativeObject {
    refs?: number;

    /** IDirect3DDevice9::GetSwapChain uses the window, CreateAdditionalSwapChain owns a separate back buffer. */
    constructor(readonly device: Direct3DDevice, private readonly additionalBackBuffer = 0n) {
    }

    /** IDirect3DSwapChain9::GetBackBuffer returns a caller-owned reference to buffer zero. */
    getBackBuffer(): bigint {
        if (!this.additionalBackBuffer) {
            return this.device.windowSurface(false);
        }
        addRef(this.additionalBackBuffer);
        return this.additionalBackBuffer;
    }

    /** IDirect3DSwapChain9::Present displays this chain's back buffer in the drawable. */
    present(): number {
        if (this.additionalBackBuffer) {
            if (this.device.lost) return E_FAIL;
            const source = peerObject<SurfaceResource>(this.additionalBackBuffer)!;
            const window = this.device.windowSurface(false);
            try {
                const dest = peerObject<SurfaceResource>(window)!;
                const result = this.device.stretchRect(source, 0, 0, source.width, source.height, dest, 0, 0, dest.width, dest.height);
                if (result !== D3D_OK) {
                    return result;
                }
            } finally {
                release(window);
            }
        }
        return this.device.present();
    }

    /** IUnknown::Release drops the chain's reference to its additional back buffer. */
    dispose(): void {
        if (this.additionalBackBuffer) {
            release(this.additionalBackBuffer);
        }
    }
}

/** IDirect3DEventQuery: the GPU is always caught up as far as the client can tell. */
export class QueryResource implements NativeObject {
    refs?: number;
}

/** IDirect3D. */
export class Direct3DResource implements NativeObject {
    refs?: number;
}

/** jagdx.D3DLIGHT: a D3DLIGHT9. */
export class LightStruct implements NativeObject {
    refs?: number;
    type = 1;
    readonly diffuse = new Float32Array(4);
    readonly specular = new Float32Array(4);
    readonly ambient = new Float32Array(4);
    readonly position = new Float32Array(3);
    readonly direction = new Float32Array([0, 0, 1]);
    range = 0;
    falloff = 0;
    readonly attenuation = new Float32Array(3);
    theta = 0;
    phi = 0;
}

/** Bytes written through GeometryBuffer.putub since the worker received its copy of a Direct3D buffer. */
export class GeometryWrites {
    first = 0;
    addressExposed = false;

    /** The first upload establishes the worker's copy of the native lock storage. */
    constructor(public end: number) {
    }

    /** Covers successful writes and the zeroing required by a non-dynamic D3DLOCK_DISCARD. */
    include(offset: number, length: number): void {
        this.first = Math.min(this.first, offset);
        this.end = Math.max(this.end, offset + length);
    }

    /** Retires a published range. A partial lock can leave writes on either side for a later unlock. */
    published(first: number, end: number): void {
        if (first <= this.first && end >= this.end) {
            this.first = Infinity;
            this.end = 0;
        } else if (first <= this.first && end > this.first) {
            this.first = end;
        } else if (end >= this.end && first < this.end) {
            this.end = first;
        }
    }
}

/** jagdx.GeometryBuffer / jagdx.PixelBuffer: where the last lock put the client's bytes. */
export class LockBufferStruct implements NativeObject {
    refs?: number;
    address = 0n;
    size = 0;
    rowPitch = 0;
    slicePitch = 0;
    geometryWrites?: GeometryWrites;
    geometryOffset = 0;

    /** Lock, LockRect and LockBox replace the Java buffer's view of the previous lock. */
    set(address: bigint, size: number, rowPitch = 0, slicePitch = 0): void {
        this.address = address;
        this.size = size;
        this.rowPitch = rowPitch;
        this.slicePitch = slicePitch;
        this.geometryWrites = undefined;
    }
}

/** jagdx.VertexElementCollection: a vertex declaration being built. */
export class ElementListStruct implements NativeObject {
    refs?: number;
    elements: VertexElement[] = [];
}

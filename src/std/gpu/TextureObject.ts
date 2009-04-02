// Copied by rs-lazarus from its std/src/gpu/TextureObject.ts into the RuneScape 2 (rev 542) client
// (built 2009-04-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E, GlUnsupported } from './GlEnums';
import { stretchRegion } from './FramebufferCopy';
import type { TextureTarget } from './GlState';
import type GpuDevice from './GpuDevice';

// GL texture objects for the WebGPU driver. Host code, not a Java port.
//
// GL keeps images per (face, level) and sampler state on the object; WebGPU wants one texture with a fixed mip chain
// and separate samplers. New GL images are unpacked on the CPU using the pixel store current at specification.
// After upload, the GPU owns every resident level. A mip excluded by a later base or level change keeps
// its texels in a separate single-level texture until it is redefined or can join the chain again. A compatible
// 2D upload can overwrite the submitted texture in queue order. Other changes build a new GPUTexture holding
// the base level and every consistent mip level. Samplers come from a cache keyed by the object's parameters.
//
// Formats (never -srgb):
//   RGBA (6408, GL_RGBA8 32856, or internal format 4) -> rgba8unorm
//   RGB  (6407, GL_RGB8 32849, or internal format 3)  -> rgba8unorm (alpha forced to 1.0)
//   LUMINANCE_ALPHA (6410, or 2)                      -> rg8unorm   (L in r, A in g; the combiner swizzles L to rgb)
//   ALPHA (6406)                                      -> r8unorm    (A in r; rgb reads 0 per the GL texture-application table)
//   LUMINANCE (6409, or 1)                            -> r8unorm    (L in r; alpha reads 1)
// 1D textures become 2D textures of height 1, 3D textures '3d', cube maps 6-layer '2d' textures with a 'cube' view.

export type BaseFormat = typeof E.GL_RGBA | typeof E.GL_RGB | typeof E.GL_LUMINANCE_ALPHA | typeof E.GL_ALPHA | typeof E.GL_LUMINANCE;

export interface LevelImage {
    readonly width: number;
    readonly height: number;
    readonly depth: number;
    readonly border: number;
    readonly internalFormat: number; // storage format
    readonly requestedFormat?: number; // GL_TEXTURE_INTERNAL_FORMAT when the device uses a fallback
    readonly base: BaseFormat;
    readonly data: Uint8Array<ArrayBuffer>; // tightly packed GPU texels (bytesPerTexel(base, internalFormat) bytes per texel)
}

type StoredImage = Omit<LevelImage, 'data'> & {
    readonly data: Uint8Array<ArrayBuffer> | null;
    readonly detached?: { texture: GPUTexture; owner: GpuDevice };
};

// The base internal format GL derives from internalformat. Throws GlUnsupported outside the inventory.
export function baseFormat(internalFormat: number): BaseFormat {
    switch (internalFormat) {
        case E.GL_RGBA16F:
        case E.GL_RGBA32F_ARB:
        case E.GL_RGBA8:
        case 4:
        case E.GL_RGBA:
            return E.GL_RGBA;
        case E.GL_RGB8:
        case 3:
        case E.GL_RGB:
            return E.GL_RGB;
        case 2:
        case E.GL_LUMINANCE_ALPHA:
            return E.GL_LUMINANCE_ALPHA;
        case E.GL_ALPHA:
            return E.GL_ALPHA;
        case 1:
        case E.GL_LUMINANCE:
            return E.GL_LUMINANCE;
        default:
            throw new GlUnsupported('texture internal format ' + internalFormat);
    }
}

export function componentCount(format: number): number {
    switch (format) {
        case E.GL_RGBA:
        case E.GL_BGRA:
            return 4;
        case E.GL_RGB:
        case E.GL_BGR:
            return 3;
        case E.GL_LUMINANCE_ALPHA:
            return 2;
        case E.GL_ALPHA:
        case E.GL_LUMINANCE:
            return 1;
        default:
            throw new GlUnsupported('pixel format ' + format);
    }
}

// GL_ARB_texture_float sized RGBA formats.
export function isFloatFormat(internalFormat: number): boolean {
    return internalFormat === E.GL_RGBA16F || internalFormat === E.GL_RGBA32F_ARB;
}

export function bytesPerTexel(base: BaseFormat, internalFormat: number = base): number {
    if (internalFormat === E.GL_RGBA32F_ARB) return 16;
    if (internalFormat === E.GL_RGBA16F) return 8;
    if (base === E.GL_RGBA || base === E.GL_RGB) return 4;
    if (base === E.GL_LUMINANCE_ALPHA) return 2;
    return 1;
}

export function gpuFormat(base: BaseFormat, internalFormat: number = base): GPUTextureFormat {
    if (internalFormat === E.GL_RGBA32F_ARB) return 'rgba32float';
    if (internalFormat === E.GL_RGBA16F) return 'rgba16float';
    if (base === E.GL_RGBA || base === E.GL_RGB) return 'rgba8unorm';
    if (base === E.GL_LUMINANCE_ALPHA) return 'rg8unorm';
    return 'r8unorm';
}

export interface UnpackState {
    readonly alignment: number;
    readonly rowLength: number;
    readonly skipRows: number;
    readonly skipPixels: number;
}

// Reads a width x height x depth image of `components` unsigned bytes per pixel from src (the bytes GL reads, starting
// at the buffer position) with the GL unpack rules (2.1 section 3.6.4): row length l = ROW_LENGTH or width, row stride
// k = a * ceil(n * l / a) for one-byte elements, image stride k * height, SKIP_PIXELS and SKIP_ROWS applied first.
// By default the result owns its pixels. A synchronous reader can borrow contiguous rows directly from the client.
export function unpackImage(src: Uint8Array, width: number, height: number, depth: number, components: number, unpack: UnpackState): Uint8Array<ArrayBuffer>;
export function unpackImage(src: Uint8Array, width: number, height: number, depth: number, components: number, unpack: UnpackState, borrow: boolean): Uint8Array;
export function unpackImage(src: Uint8Array, width: number, height: number, depth: number, components: number, unpack: UnpackState, borrow = false): Uint8Array {
    const l = unpack.rowLength > 0 ? unpack.rowLength : width;
    const a = unpack.alignment;
    const rowStride = a * Math.ceil((components * l) / a);
    const imageStride = rowStride * height;
    const skip = unpack.skipPixels * components + unpack.skipRows * rowStride;
    const rowBytes = width * components;
    const length = rowBytes * height * depth;
    if (length === 0) return new Uint8Array(0);
    const last = skip + (depth - 1) * imageStride + (height - 1) * rowStride + rowBytes;
    if (last > src.length) throw new RangeError('GL image needs ' + last + ' bytes, the buffer holds ' + src.length);
    if (rowStride === rowBytes) {
        const rows = skip === 0 && length === src.length ? src : src.subarray(skip, last);
        return borrow ? rows : new Uint8Array(rows);
    }
    const out = new Uint8Array(length);
    for (let z = 0; z < depth; z++) {
        for (let y = 0; y < height; y++) {
            const from = skip + z * imageStride + y * rowStride;
            out.set(src.subarray(from, from + rowBytes), (z * height + y) * rowBytes);
        }
    }
    return out;
}

/** GL_ARB_texture_float RGBA storage for glTexImage and glTexSubImage. */
export function unpackFloatRgba(src: Uint8Array | null, width: number, height: number, depth: number, unpack: UnpackState, type: number, internalFormat: number): Uint8Array<ArrayBuffer> {
    if (internalFormat === E.GL_RGBA16F) return unpackRgba16f(src, width, height, depth, unpack, type);
    if (src !== null && type === E.GL_FLOAT) return unpackImage(src, width, height, depth, 16, unpack);
    const values = new Float32Array(width * height * depth * 4);
    if (src !== null) {
        const half = type === E.GL_HALF_FLOAT;
        const data = unpackImage(src, width, height, depth, half ? 8 : 4, unpack, true);
        const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
        for (let i = 0; i < values.length; i++) values[i] = half ? view.getFloat16(i * 2, true) : data[i] / 255;
    }
    return new Uint8Array(values.buffer);
}

// GL_ARB_texture_float and GL_ARB_half_float_pixel: preserve half-float uploads and convert other RGBA inputs.
export function unpackRgba16f(src: Uint8Array | null, width: number, height: number, depth: number, unpack: UnpackState, type: number = E.GL_FLOAT): Uint8Array<ArrayBuffer> {
    if (src !== null && type === E.GL_HALF_FLOAT) return unpackImage(src, width, height, depth, 8, unpack);
    const out = new Uint16Array(width * height * depth * 4);
    if (src === null || out.length === 0) return new Uint8Array(out.buffer);
    if (type === E.GL_UNSIGNED_BYTE) {
        const values = unpackImage(src, width, height, depth, 4, unpack, true);
        const view = new DataView(out.buffer);
        for (let i = 0; i < values.length; i++) view.setFloat16(i * 2, values[i] / 255, true);
        return new Uint8Array(out.buffer);
    }
    const stride = (unpack.rowLength || width) * 16;
    const skip = unpack.skipRows * stride + unpack.skipPixels * 16;
    const input = new DataView(src.buffer, src.byteOffset, src.byteLength);
    let dest = 0;
    for (let row = 0; row < height * depth; row++) {
        let cursor = skip + row * stride;
        for (let channel = 0; channel < width * 4; channel++, cursor += 4) {
            const bits = input.getUint32(cursor, true);
            const sign = (bits >>> 16) & 0x8000;
            const magnitude = bits & 0x7fffffff;
            let half: number;
            if (magnitude >= 0x477ff000) half = magnitude > 0x7f800000 ? 0x7fff : 0x7c00;
            else if (magnitude >= 0x38800000) half = (magnitude - 0x38000000 + 0x1000) >>> 13;
            else {
                // The jaggl upload rounds the significand before shifting it into the half subnormal range.
                const shift = 126 - (magnitude >>> 23);
                half = shift >= 25 ? 0 : ((0x800000 | (magnitude & 0x7fffff)) + 0x1000) >>> shift;
            }
            out[dest++] = sign | half;
        }
    }
    return new Uint8Array(out.buffer);
}

// Converts packed source pixels of `format` into GPU texels for `base` (GL 2.1 table 3.15/3.16 conversion through RGBA).
// GL_RGB maps to WebGPU rgba8unorm with alpha forced to 255 on every texel.
export function convertPixels(data: Uint8Array<ArrayBuffer>, format: number, base: BaseFormat): Uint8Array<ArrayBuffer> {
    if (format === base && base !== E.GL_RGB) return data;
    if (base === E.GL_RGB) {
        if (format === E.GL_BGRA) {
            for (let i = 0; i < data.length; i += 4) {
                const blue = data[i];
                data[i] = data[i + 2];
                data[i + 2] = blue;
                data[i + 3] = 0xff;
            }
            return data;
        }
        if (format === E.GL_RGBA) {
            for (let i = 3; i < data.length; i += 4) {
                data[i] = 0xff;
            }
            return data;
        }
        if (format === E.GL_RGB) {
            const out = new Uint8Array(((data.length / 3) | 0) * 4);
            for (let src = 0, dst = 0; src < data.length; src += 3, dst += 4) {
                out[dst] = data[src];
                out[dst + 1] = data[src + 1];
                out[dst + 2] = data[src + 2];
                out[dst + 3] = 0xff;
            }
            return out;
        }
        if (format === E.GL_BGR) {
            const out = new Uint8Array(((data.length / 3) | 0) * 4);
            for (let src = 0, dst = 0; src < data.length; src += 3, dst += 4) {
                out[dst] = data[src + 2];
                out[dst + 1] = data[src + 1];
                out[dst + 2] = data[src];
                out[dst + 3] = 0xff;
            }
            return out;
        }
    }
    if (base === E.GL_RGBA) {
        if (format === E.GL_BGRA) {
            for (let i = 0; i < data.length; i += 4) {
                const blue = data[i];
                data[i] = data[i + 2];
                data[i + 2] = blue;
            }
            return data;
        }
        if (format === E.GL_RGB) {
            const out = new Uint8Array(((data.length / 3) | 0) * 4);
            for (let src = 0, dst = 0; src < data.length; src += 3, dst += 4) {
                out[dst] = data[src];
                out[dst + 1] = data[src + 1];
                out[dst + 2] = data[src + 2];
                out[dst + 3] = 0xff;
            }
            return out;
        }
        if (format === E.GL_BGR) {
            const out = new Uint8Array(((data.length / 3) | 0) * 4);
            for (let src = 0, dst = 0; src < data.length; src += 3, dst += 4) {
                out[dst] = data[src + 2];
                out[dst + 1] = data[src + 1];
                out[dst + 2] = data[src];
                out[dst + 3] = 0xff;
            }
            return out;
        }
    }
    throw new GlUnsupported('texture upload from format ' + format + ' into base format ' + base);
}

const FACE_COUNT = 6;

export function cubeFaceIndex(target: number): number {
    return target - E.GL_TEXTURE_CUBE_MAP_POSITIVE_X;
}

export function isCubeFace(target: number): boolean {
    return target >= E.GL_TEXTURE_CUBE_MAP_POSITIVE_X && target <= E.GL_TEXTURE_CUBE_MAP_NEGATIVE_Z;
}

function isMipmapFilter(filter: number): boolean {
    return filter !== E.GL_NEAREST && filter !== E.GL_LINEAR;
}

export interface SamplerKey {
    readonly minFilter: number;
    readonly magFilter: number;
    readonly wrapS: number;
    readonly wrapT: number;
    readonly wrapR: number;
}

export function samplerKeyString(k: SamplerKey): string {
    return k.minFilter + ',' + k.magFilter + ',' + k.wrapS + ',' + k.wrapT + ',' + k.wrapR;
}

function addressMode(wrap: number): GPUAddressMode {
    if (wrap === E.GL_REPEAT) return 'repeat';
    if (wrap === E.GL_CLAMP_TO_EDGE) return 'clamp-to-edge';
    throw new GlUnsupported('texture wrap mode ' + wrap);
}

// GPU sampler state for a GL sampler key. A non-mipmapped GL min filter samples only the base level, hence
// lodMaxClamp 0.
export function samplerDescriptor(k: SamplerKey): GPUSamplerDescriptor {
    const min = k.minFilter;
    const linearMin = min === E.GL_LINEAR || min === E.GL_LINEAR_MIPMAP_NEAREST || min === E.GL_LINEAR_MIPMAP_LINEAR;
    const linearMip = min === E.GL_NEAREST_MIPMAP_LINEAR || min === E.GL_LINEAR_MIPMAP_LINEAR;
    const linearMag = k.magFilter === E.GL_LINEAR;
    return {
        addressModeU: addressMode(k.wrapS),
        addressModeV: addressMode(k.wrapT),
        addressModeW: addressMode(k.wrapR),
        magFilter: linearMag ? 'linear' : 'nearest',
        minFilter: linearMin ? 'linear' : 'nearest',
        mipmapFilter: linearMip ? 'linear' : 'nearest',
        lodMinClamp: 0,
        lodMaxClamp: isMipmapFilter(min) ? 32 : 0,
        maxAnisotropy: linearMin && linearMag && linearMip ? 16 : 1
    };
}

export class TextureObject {
    renderAttachment = false;
    // rs-lazarus supersampling: a render target that holds part of the window (GLPostProcessing's capture) is stored
    // at the window's display scale, like the window itself; its GL size stays its image's. See scaledExtent.
    private renderScale: { readonly x: number; readonly y: number } | null = null;
    readonly name: number;
    readonly target: TextureTarget;
    readonly viewDim: GPUTextureViewDimension;
    // Parameters (GL defaults: NEAREST_MIPMAP_LINEAR / LINEAR / REPEAT).
    minFilter: number = E.GL_NEAREST_MIPMAP_LINEAR;
    magFilter: number = E.GL_LINEAR;
    wrapS: number = E.GL_REPEAT;
    wrapT: number = E.GL_REPEAT;
    wrapR: number = E.GL_REPEAT;
    // images[face][level]; one face except for cube maps.
    readonly images: Map<number, StoredImage>[];
    private level0: StoredImage | null = null;
    level0Base: BaseFormat | 0 = 0;
    /**
     * GL_ARB_texture_rectangle (jaggl): a rectangle texture, stored as this 2D texture. Fixed-function
     * texture coordinates address it in texels; GlState.fixedTextureMatrix scales them to 0..1.
     */
    rectangle = false;
    deleted = false;
    // Bumped by every image change; the realized GPU texture remembers the version it was built from.
    version = 0;
    gpu: GPUTexture | null = null;
    gpuVersion = -1;
    gpuLevels = 0;
    private gpuRenderAttachment = false;
    private residentDevice: GpuDevice | null = null;
    private lastUseEpoch = -1;
    private complete?: boolean;
    private samplerDevice?: GpuDevice;
    private gpuSampler?: GPUSampler;

    constructor(name: number, target: TextureTarget) {
        this.name = name;
        this.target = target;
        this.viewDim = target === E.GL_TEXTURE_3D ? '3d' : target === E.GL_TEXTURE_CUBE_MAP ? 'cube' : '2d';
        this.images = Array.from({ length: target === E.GL_TEXTURE_CUBE_MAP ? FACE_COUNT : 1 }, () => new Map());
    }

    setImage(face: number, level: number, image: LevelImage): void {
        const old = this.images[face].get(level);
        if (old?.detached) {
            old.detached.owner.retire(old.detached.texture);
        }
        this.images[face].set(level, image);
        if (face === 0 && level === 0) {
            this.level0 = image;
            this.level0Base = image.base;
        }
        this.version++;
        this.complete = undefined;
    }

    /** Stores the texture at `x` x `y` its GL size from its next realization (contents undefined, as a new target's). */
    setRenderScale(x: number, y: number): void {
        if ((this.renderScale?.x ?? 1) === x && (this.renderScale?.y ?? 1) === y) {
            return;
        }
        this.renderScale = x === 1 && y === 1 ? null : { x, y };
        this.version++;
    }

    // The scaled size of a render target's storage, or null to store it at its GL size: only a single-level 2D
    // texture whose texels were never uploaded (rendered into, not sampled from data) is scaled.
    private scaledExtent(base: StoredImage, levels: number): { width: number; height: number } | null {
        const scale = this.renderScale;
        if (scale === null || this.target !== E.GL_TEXTURE_2D || levels !== 1 || this.images[0].size !== 1) {
            return null;
        }
        if (base.data !== null && base.data.some(byte => byte !== 0)) {
            return null;
        }
        const width = Math.max(1, Math.round(base.width * scale.x)),
            height = Math.max(1, Math.round(base.height * scale.y));
        return width === base.width && height === base.height ? null : { width, height };
    }

    /** Whether the GPU texture is stored larger than its GL size (setRenderScale). */
    get scaledResident(): boolean {
        const base = this.level0;
        return this.gpu !== null && base !== null && (this.gpu.width !== base.width || this.gpu.height !== base.height);
    }

    setParameter(pname: number, value: number): void {
        switch (pname) {
            case E.GL_TEXTURE_MIN_FILTER:
                if (this.minFilter === value) {
                    return;
                }
                this.minFilter = value;
                this.complete = undefined;
                break;
            case E.GL_TEXTURE_MAG_FILTER:
                if (this.magFilter === value) {
                    return;
                }
                this.magFilter = value;
                break;
            case E.GL_TEXTURE_WRAP_S:
                if (this.wrapS === value) {
                    return;
                }
                this.wrapS = value;
                break;
            case E.GL_TEXTURE_WRAP_T:
                if (this.wrapT === value) {
                    return;
                }
                this.wrapT = value;
                break;
            case E.GL_TEXTURE_WRAP_R:
                if (this.wrapR === value) {
                    return;
                }
                this.wrapR = value;
                break;
        }
        this.gpuSampler = undefined;
    }

    samplerKey(): SamplerKey {
        return { minFilter: this.minFilter, magFilter: this.magFilter, wrapS: this.wrapS, wrapT: this.wrapT, wrapR: this.wrapR };
    }

    sampler(gpu: GpuDevice): GPUSampler {
        if (this.gpuSampler === undefined || this.samplerDevice !== gpu) {
            this.gpuSampler = gpu.sampler(this.samplerKey());
            this.samplerDevice = gpu;
        }
        return this.gpuSampler;
    }

    // The number of mip levels a complete mipmap chain needs for the base image (GL 2.1 3.8.10: log2 of the largest
    // dimension, plus 1).
    static chainLength(width: number, height: number, depth: number): number {
        let n = 1;
        let size = Math.max(width, height, depth);
        while (size > 1) {
            size = size >> 1;
            n++;
        }
        return n;
    }

    // The consistent levels from the base level down: each level halves every dimension (minimum 1) and keeps the base
    // internal format and border. Stops at the first missing or inconsistent level.
    private consistentLevels(face: number): number {
        const levels = this.images[face];
        const base = face === 0 ? (this.level0 ?? undefined) : levels.get(0);
        if (base === undefined) {
            return 0;
        }
        let n = 1;
        let w = base.width,
            h = base.height,
            d = base.depth;
        const max = TextureObject.chainLength(w, h, d);
        while (n < max) {
            w = Math.max(1, w >> 1);
            h = Math.max(1, h >> 1);
            d = Math.max(1, d >> 1);
            const img = levels.get(n);
            if (img === undefined || img.width !== w || img.height !== h || img.depth !== d || img.internalFormat !== base.internalFormat || img.requestedFormat !== base.requestedFormat || img.border !== base.border) {
                break;
            }
            n++;
        }
        return n;
    }

    // GL texture completeness (2.1 3.8.10). Base level defined with non-zero size; with a mipmap min filter, every
    // level down to 1x1 consistent; cube maps also need six square faces of equal size and format ("cube complete").
    isComplete(): boolean {
        return (this.complete ??= this.checkComplete());
    }

    private checkComplete(): boolean {
        const base = this.level0;
        if (base === null || base.width === 0 || base.height === 0 || base.depth === 0) {
            return false;
        }
        const needed = isMipmapFilter(this.minFilter) ? TextureObject.chainLength(base.width, base.height, base.depth) : 1;
        for (let face = 0; face < this.images.length; face++) {
            const img = face === 0 ? base : this.images[face].get(0);
            if (img === undefined || img.width !== base.width || img.height !== base.height || img.internalFormat !== base.internalFormat || img.requestedFormat !== base.requestedFormat || img.border !== base.border) {
                return false;
            }
            if (this.target === E.GL_TEXTURE_CUBE_MAP && img.width !== img.height) {
                return false;
            }
            if (this.consistentLevels(face) < needed) {
                return false;
            }
        }
        return true;
    }

    baseImage(): StoredImage | null {
        return this.level0;
    }

    // A submitted frame has finished encoding its references to this texture. A queue write now follows
    // those reads and snapshots the caller's bytes before it can refill its pixel buffer.
    updateResident2D(gpu: GpuDevice, width: number, height: number, internalFormat: number, bytesPerRow: number, pixels: Uint8Array): boolean {
        if (this.gpu === null || this.residentDevice !== gpu || this.lastUseEpoch === gpu.epoch || this.gpuVersion !== this.version || this.scaledResident) {
            return false;
        }
        const base = this.baseImage();
        if (!base || base.width !== width || base.height !== height || base.internalFormat !== internalFormat) {
            return false;
        }
        gpu.device.queue.writeTexture({ texture: this.gpu }, pixels, { bytesPerRow }, [width, height]);
        this.gpuVersion = ++this.version;
        return true;
    }

    /**
     * glTexSubImage: replaces a `width` x `height` x `depth` region of an image already specified, with texels already
     * converted to its GPU format. A CPU level consumes the pixels here. A queue write snapshots the pixels for a
     * resident level. If the encoder already references it, stage the write after its earlier draws. Returns a GL error, or 0.
     */
    subImage(gpu: GpuDevice | null, face: number, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, texels: Uint8Array): number {
        const img = this.images[face].get(level);
        if (img === undefined) {
            return E.GL_INVALID_OPERATION;
        }
        if (x < 0 || y < 0 || z < 0 || width < 0 || height < 0 || depth < 0 || x + width > img.width || y + height > img.height || z + depth > img.depth) {
            return E.GL_INVALID_VALUE;
        }
        if (width === 0 || height === 0 || depth === 0) {
            return 0;
        }
        const texel = bytesPerTexel(img.base, img.internalFormat);
        const rowBytes = width * texel;
        if (img.data !== null) {
            for (let slice = 0; slice < depth; slice++) {
                for (let row = 0; row < height; row++) {
                    const from = (slice * height + row) * rowBytes;
                    const to = (((z + slice) * img.height + y + row) * img.width + x) * texel;
                    img.data.set(texels.subarray(from, from + rowBytes), to);
                }
            }
            this.version++;
            return 0;
        }
        let target = img.detached?.texture ?? (this.residentDevice === gpu ? this.gpu : null);
        if (gpu === null || target === null) {
            return 0;
        }
        if (target === this.gpu && this.scaledResident) {
            this.setRenderScale(1, 1);
            target = this.realize(gpu, true);
        }
        const is3d = this.target === E.GL_TEXTURE_3D;
        const extent = { width, height, depthOrArrayLayers: depth };
        const destination = { texture: target, mipLevel: img.detached ? 0 : level, origin: { x, y, z: is3d ? z : img.detached ? 0 : face } };
        const layout = { bytesPerRow: rowBytes, rowsPerImage: height };
        if (!img.detached && this.gpuVersion === this.version && this.lastUseEpoch !== gpu.epoch) {
            gpu.device.queue.writeTexture(destination, texels, layout, extent);
            return 0;
        }
        const staging = gpu.device.createTexture({
            label: 'gl-texture-sub-' + this.name,
            dimension: is3d ? '3d' : '2d',
            size: extent,
            format: gpuFormat(img.base, img.internalFormat),
            usage: GPUTextureUsage.COPY_SRC | GPUTextureUsage.COPY_DST
        });
        gpu.device.queue.writeTexture({ texture: staging }, texels, layout, extent);
        gpu.endPass();
        gpu.getEncoder().copyTextureToTexture({ texture: staging }, destination, extent);
        gpu.retire(staging);
        return 0;
    }

    // Builds (or reuses) the GPUTexture for the current images. Requires a complete texture. Uploads go through
    // queue.writeTexture into a texture no encoded command references yet, so they are ordered before every later draw.
    // The replaced texture goes to `retire`, which destroys it only after the commands that may read it are submitted.
    // `forWrite`: for writing into (glCopyTexSubImage), which GL allows on a texture that is not complete yet; it is
    // built from the consistent levels it has.
    realize(gpu: GpuDevice, forWrite = false): GPUTexture {
        this.lastUseEpoch = gpu.epoch;
        if (this.gpu !== null && this.residentDevice === gpu && this.gpuVersion === this.version && (!this.renderAttachment || this.gpuRenderAttachment)) {
            return this.gpu;
        }
        const base = this.baseImage();
        if (base === null || (!forWrite && !this.isComplete())) {
            throw new Error('WebGpuGL: realize of incomplete texture ' + this.name);
        }
        let levels = Number.MAX_SAFE_INTEGER;
        for (let face = 0; face < this.images.length; face++) {
            levels = Math.min(levels, Math.max(1, this.consistentLevels(face)));
        }
        const format = gpuFormat(base.base, base.internalFormat);
        const is3d = this.target === E.GL_TEXTURE_3D;
        const device = gpu.device;
        const scaled = this.scaledExtent(base, levels);
        const texture = device.createTexture({
            label: 'gl-texture-' + this.name,
            dimension: is3d ? '3d' : '2d',
            size: { width: scaled?.width ?? base.width, height: scaled?.height ?? base.height, depthOrArrayLayers: is3d ? base.depth : this.images.length },
            mipLevelCount: levels,
            format,
            usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.COPY_SRC | (this.renderAttachment ? GPUTextureUsage.RENDER_ATTACHMENT : 0)
        });
        const changes: { face: number; level: number; image: StoredImage }[] = [];
        try {
            for (let face = 0; face < this.images.length; face++) {
                for (const [level, img] of this.images[face]) {
                    const extent = { width: img.width, height: img.height, depthOrArrayLayers: is3d ? img.depth : 1 };
                    const origin = { x: 0, y: 0, z: is3d ? 0 : face };
                    const resident = img.detached?.owner === gpu ? img.detached.texture : this.residentDevice === gpu ? this.gpu : null;
                    if (scaled !== null) {
                        // A supersampled render target: its rendered texels carry over at the same storage size; zero
                        // texels (no upload) are the new texture's own, and a different scale starts it afresh.
                        if (img.data === null && resident !== null && resident.width === scaled.width && resident.height === scaled.height) {
                            gpu.endPass();
                            gpu.getEncoder().copyTextureToTexture({ texture: resident }, { texture }, { width: scaled.width, height: scaled.height });
                        }
                        if (img.data !== null || img.detached) {
                            changes.push({ face, level, image: { ...img, data: null, detached: undefined } });
                        }
                        continue;
                    }
                    if (level >= levels) {
                        if (img.data !== null || img.detached) {
                            continue;
                        }
                        if (!resident) {
                            throw new Error('WebGpuGL: missing resident texture level');
                        }
                        // Replacing an intermediate mip can exclude its unaffected descendants. Preserve just
                        // those images, so a later compatible chain can use them without pinning the old base.
                        const detached = device.createTexture({
                            label: 'gl-texture-mip-' + this.name,
                            dimension: is3d ? '3d' : '2d',
                            size: extent,
                            format: gpuFormat(img.base, img.internalFormat),
                            usage: GPUTextureUsage.COPY_SRC | GPUTextureUsage.COPY_DST
                        });
                        changes.push({ face, level, image: { ...img, detached: { texture: detached, owner: gpu } } });
                        gpu.endPass();
                        gpu.getEncoder().copyTextureToTexture({ texture: resident, mipLevel: level, origin }, { texture: detached }, extent);
                        continue;
                    }
                    const destination = { texture, mipLevel: level, origin };
                    if (img.data !== null) {
                        device.queue.writeTexture(
                            destination,
                            img.data,
                            {
                                offset: 0,
                                bytesPerRow: img.width * bytesPerTexel(img.base, img.internalFormat),
                                rowsPerImage: img.height
                            },
                            extent
                        );
                    } else {
                        if (!resident) {
                            throw new Error('WebGpuGL: missing resident texture level');
                        }
                        if (level === 0 && resident === this.gpu && this.scaledResident) {
                            // A CPU update or new mip chain needs the whole resolved image on the logical grid.
                            const region = { level: 0, layer: face, width: img.width, height: img.height };
                            stretchRegion(gpu, { ...region, texture: resident }, { ...region, texture }, 0, 0, img.width, img.height, 0, 0, img.width, img.height, 'nearest');
                        } else {
                            const source = img.detached ? { texture: img.detached.texture } : { texture: resident, mipLevel: level, origin };
                            gpu.endPass();
                            gpu.getEncoder().copyTextureToTexture(source, destination, extent);
                        }
                    }
                    if (img.data !== null || img.detached) {
                        changes.push({ face, level, image: { ...img, data: null, detached: undefined } });
                    }
                }
            }
        } catch (error) {
            gpu.retire(texture);
            for (const change of changes) {
                if (change.image.detached) {
                    gpu.retire(change.image.detached.texture);
                }
            }
            throw error;
        }
        // Commit only after all copies are encoded. Display lists retain their own captured client image.
        for (const { face, level, image } of changes) {
            const old = this.images[face].get(level);
            if (old?.detached) {
                old.detached.owner.retire(old.detached.texture);
            }
            this.images[face].set(level, image);
            if (face === 0 && level === 0) {
                this.level0 = image;
                this.level0Base = image.base;
            }
        }
        if (this.gpu !== null) {
            (this.residentDevice ?? gpu).retire(this.gpu);
        }
        this.gpu = texture;
        this.residentDevice = gpu;
        this.gpuVersion = this.version;
        this.gpuLevels = levels;
        this.gpuRenderAttachment = this.renderAttachment;
        return texture;
    }

    // The view the shaders bind for this object's target.
    viewDimension(): GPUTextureViewDimension {
        if (this.target === E.GL_TEXTURE_3D) {
            return '3d';
        }
        if (this.target === E.GL_TEXTURE_CUBE_MAP) {
            return 'cube';
        }
        return '2d';
    }

    destroy(retire: (old: GPUTexture) => void): void {
        this.deleted = true;
        if (this.gpu !== null) {
            retire(this.gpu);
        }
        for (let face = 0; face < this.images.length; face++) {
            const levels = this.images[face];
            for (const [level, img] of levels) {
                if (img.detached) {
                    retire(img.detached.texture);
                    const next: StoredImage = { ...img, detached: undefined };
                    levels.set(level, next);
                    if (face === 0 && level === 0) {
                        this.level0 = next;
                    }
                }
            }
        }
        this.gpu = null;
        this.gpuRenderAttachment = false;
        this.residentDevice = null;
    }
}

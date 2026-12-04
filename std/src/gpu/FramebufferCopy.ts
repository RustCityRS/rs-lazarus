import type GpuDevice from './GpuDevice';
import { DEPTH_FORMAT } from './GpuDevice';

// glCopyTexSubImage2D / glCopyTexImage2D: a region of the window into a texture level. Host code, not a Java port.
//
// The back buffer keeps GL window row y at texture row (height - 1 - y), and when supersampled (rs-lazarus) it is the
// display size rather than the GL window size, so the copy is a render pass that samples the region (flipped back to
// GL's bottom-up rows, filtered down to one texel per GL pixel) rather than a texture copy.

const programs = new WeakMap<GPUDevice, Map<string, { pipeline: GPURenderPipeline; sampler: GPUSampler }>>();

const shaderSource = `
struct Copy { src: vec4f, dst: vec4f, scale: vec4f, bias: vec4f }
@group(0) @binding(0) var<uniform> copy: Copy;
@group(0) @binding(1) var window: texture_2d<f32>;
@group(0) @binding(2) var linearSampler: sampler;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
// Map a destination texel to the normalized source rectangle used by both copy operations.
fn sampleSource(position: vec2f) -> vec4f {
    let local = (position - copy.dst.xy) / copy.dst.zw;
    return textureSampleLevel(window, linearSampler, copy.src.xy + local * copy.src.zw, 0);
}
// glCopyTexSubImage applies GL's pixel-transfer scale, bias and clamp.
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return clamp(sampleSource(position.xy) * copy.scale + copy.bias, vec4f(0), vec4f(1));
}
// Framebuffer blits and D3D9 StretchRect preserve the range of floating-point attachments.
@fragment fn blit(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return sampleSource(position.xy);
}`;

/** GL's pixel transfer colour scale and bias (RGBA). */
export interface PixelTransfer {
    readonly pixelScale: ArrayLike<number>;
    readonly pixelBias: ArrayLike<number>;
}

const IDENTITY: PixelTransfer = { pixelScale: [1, 1, 1, 1], pixelBias: [0, 0, 0, 0] };

/** Where a copy reads: the window (top-down rows), or a level/layer of a framebuffer object's attachment (bottom-up). */
export interface CopySource {
    readonly level: number;
    readonly layer: number;
    readonly bottomUp: boolean;
}

const WINDOW: CopySource = { level: 0, layer: 0, bottomUp: false };

/**
 * Copies the window rectangle (x, y, width, height) in GL coordinates of a `windowWidth` x `windowHeight` window,
 * held by `window` at any scale, to texels (xoffset, yoffset) of `dest` (mip `level`, array layer `layer`), the
 * window's GL row y going to texel row yoffset. Pass null for a framebuffer blit without GL pixel transfer.
 */
export function copyWindowToTexture(
    gpu: GpuDevice,
    window: GPUTexture,
    windowWidth: number,
    windowHeight: number,
    dest: GPUTexture,
    level: number,
    layer: number,
    xoffset: number,
    yoffset: number,
    x: number,
    y: number,
    width: number,
    height: number,
    transfer: PixelTransfer | null = IDENTITY,
    source: CopySource = WINDOW,
    filter: GPUFilterMode = 'linear'
): void {
    if (width <= 0 || height <= 0 || windowWidth <= 0 || windowHeight <= 0) return;
    const device = gpu.device;
    let byFormat = programs.get(device);
    if (!byFormat) programs.set(device, (byFormat = new Map()));
    const fragment = transfer === null ? 'blit' : 'fragment';
    const key = dest.format + '/' + dest.sampleCount + '/' + filter + '/' + fragment;
    let program = byFormat.get(key);
    if (!program) {
        const module = device.createShaderModule({ label: 'gl-copy-tex-image', code: shaderSource });
        program = {
            pipeline: device.createRenderPipeline({
                label: 'gl-copy-tex-image',
                layout: 'auto',
                multisample: { count: dest.sampleCount },
                vertex: { module, entryPoint: 'vertex' },
                fragment: { module, entryPoint: fragment, targets: [{ format: dest.format }] }
            }),
            sampler: device.createSampler({ minFilter: filter, magFilter: filter, addressModeU: 'clamp-to-edge', addressModeV: 'clamp-to-edge' })
        };
        byFormat.set(key, program);
    }
    const { pipeline, sampler } = program;
    // GL row y of the window is at normalized v = 1 - y / windowHeight of the top-down buffer; an attachment keeps it
    // at v = y / height.
    const { pixelScale: k, pixelBias: b } = transfer ?? IDENTITY;
    const v0 = source.bottomUp ? y / windowHeight : 1 - y / windowHeight;
    const dv = source.bottomUp ? height / windowHeight : -height / windowHeight;
    const data = Float32Array.of(x / windowWidth, v0, width / windowWidth, dv, xoffset, yoffset, width, height, k[0], k[1], k[2], k[3], b[0], b[1], b[2], b[3]);
    const slot = gpu.uniform(new Uint8Array(data.buffer));
    const group = device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
            { binding: 0, resource: { buffer: slot.buffer, offset: slot.offset, size: data.byteLength } },
            { binding: 1, resource: window.createView({ dimension: '2d', baseMipLevel: source.level, mipLevelCount: 1, baseArrayLayer: source.layer, arrayLayerCount: 1 }) },
            { binding: 2, resource: sampler }
        ]
    });
    const destWidth = Math.max(1, dest.width >> level);
    const destHeight = Math.max(1, dest.height >> level);
    const x0 = Math.max(0, xoffset);
    const y0 = Math.max(0, yoffset);
    const x1 = Math.min(destWidth, xoffset + width);
    const y1 = Math.min(destHeight, yoffset + height);
    if (x1 <= x0 || y1 <= y0) return;
    gpu.endPass();
    // A 3D texture's `layer` is a depth slice, drawn through a 3D view.
    const is3d = dest.dimension === '3d';
    const view = is3d ? dest.createView({ dimension: '3d', baseMipLevel: level, mipLevelCount: 1 }) : dest.createView({ dimension: '2d', baseMipLevel: level, mipLevelCount: 1, baseArrayLayer: layer, arrayLayerCount: 1 });
    const attachment: GPURenderPassColorAttachment = { view, loadOp: 'load', storeOp: 'store' };
    if (is3d) attachment.depthSlice = layer;
    const pass = gpu.getEncoder().beginRenderPass({ label: 'gl-copy-tex-image', colorAttachments: [attachment] });
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, group);
    pass.setViewport(0, 0, destWidth, destHeight, 0, 1);
    pass.setScissorRect(x0, y0, x1 - x0, y1 - y0);
    pass.draw(3);
    pass.end();
}

/** One level and layer of a framebuffer object attachment (GL rows bottom-up), as FramebufferObject hands it out. */
export interface AttachmentRegion {
    readonly texture: GPUTexture;
    readonly level: number;
    readonly layer: number;
    readonly width: number;
    readonly height: number;
}

/** An attachment image measured in its storage texels. */
function storageOf(image: AttachmentRegion): AttachmentRegion {
    return { ...image, width: Math.max(1, image.texture.width >> image.level), height: Math.max(1, image.texture.height >> image.level) };
}

/**
 * glBlitFramebufferEXT's colour or depth copy between two framebuffer object attachments: the `width` x `height` rectangle
 * at (srcX, srcY) of `source` to (dstX, dstY) of `dest`, unscaled in GL terms, clipped to both. Both keep GL rows
 * bottom-up. Supersampled images (more storage texels than GL pixels) are measured in their storage texels: a
 * multisample source resolves (resolveRegion); same-size regions of one format copy exactly (a float capture keeps
 * values above 1 for the bloom threshold); anything else (formats, scales) converts through a draw.
 */
export function blitRegion(gpu: GpuDevice, source: AttachmentRegion, dest: AttachmentRegion, srcX: number, srcY: number, dstX: number, dstY: number, width: number, height: number, scissor?: Int32Array): void {
    if (source.texture === dest.texture && source.level === dest.level && source.layer === dest.layer && srcX === dstX && srcY === dstY) return;
    if (scissor) {
        width = Math.min(width, scissor[0] + scissor[2] - dstX);
        height = Math.min(height, scissor[1] + scissor[3] - dstY);
    }
    const clipX = Math.max(0, -srcX, -dstX, scissor ? scissor[0] - dstX : 0);
    const clipY = Math.max(0, -srcY, -dstY, scissor ? scissor[1] - dstY : 0);
    srcX += clipX;
    dstX += clipX;
    srcY += clipY;
    dstY += clipY;
    width = Math.min(width - clipX, source.width - srcX, dest.width - dstX);
    height = Math.min(height - clipY, source.height - srcY, dest.height - dstY);
    if (width <= 0 || height <= 0) return;
    if (!stretchRegion(gpu, source, dest, srcX, srcY, width, height, dstX, dstY, width, height)) {
        throw new Error('glBlitFramebufferEXT incompatible attachment images');
    }
}

/** IDirect3DDevice9::StretchRect copies or resolves a surface rectangle in storage row order. */
export function stretchRegion(gpu: GpuDevice, source: AttachmentRegion, dest: AttachmentRegion,
    srcX: number, srcY: number, srcWidth: number, srcHeight: number, dstX: number, dstY: number, dstWidth: number, dstHeight: number,
    filter: GPUFilterMode = 'linear'): boolean {
    if (source.texture === dest.texture && source.level === dest.level && source.layer === dest.layer) {
        return false;
    }
    // The GL rectangles in each image's storage texels: a supersampled render target (the bloom capture and its
    // resolve target, at the window's display scale) holds more texels than its GL size.
    const src = storageOf(source),
        dst = storageOf(dest);
    const sx0 = Math.round((srcX * src.width) / source.width),
        sy0 = Math.round((srcY * src.height) / source.height),
        sw = Math.min(Math.round(((srcX + srcWidth) * src.width) / source.width), src.width) - sx0,
        sh = Math.min(Math.round(((srcY + srcHeight) * src.height) / source.height), src.height) - sy0;
    const dx0 = Math.round((dstX * dst.width) / dest.width),
        dy0 = Math.round((dstY * dst.height) / dest.height),
        dw = Math.min(Math.round(((dstX + dstWidth) * dst.width) / dest.width), dst.width) - dx0,
        dh = Math.min(Math.round(((dstY + dstHeight) * dst.height) / dest.height), dst.height) - dy0;
    if (sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0) return true;
    const sameSize = sw === dw && sh === dh;
    const depth = src.texture.format === DEPTH_FORMAT;
    if (depth !== (dst.texture.format === DEPTH_FORMAT)) return false;
    // WebGPU texture copies of depth or multisampled attachments must cover the entire subresource.
    const whole = sx0 === 0 && sy0 === 0 && dx0 === 0 && dy0 === 0 && sw === src.width && sh === src.height && dw === dst.width && dh === dst.height;
    if (sameSize && src.texture.format === dst.texture.format && src.texture.sampleCount === dst.texture.sampleCount && (whole || (!depth && src.texture.sampleCount === 1))) {
        gpu.endPass();
        gpu.getEncoder().copyTextureToTexture(
            { texture: src.texture, mipLevel: src.level, origin: { x: sx0, y: sy0, z: src.layer } },
            { texture: dst.texture, mipLevel: dst.level, origin: { x: dx0, y: dy0, z: dst.layer } },
            { width: sw, height: sh, depthOrArrayLayers: 1 }
        );
        return true;
    }
    if (!depth && src.texture.sampleCount > 1 && dst.texture.sampleCount > 1) return false;
    if (depth || src.texture.sampleCount > 1) {
        const ratioX = sw / dw,
            ratioY = sh / dh;
        resolveRegion(gpu, src, dst, ratioX, ratioY, sx0 - dx0 * ratioX, sy0 - dy0 * ratioY, dx0, dy0, dw, dh);
        return true;
    }
    // Converting formats or scales: a draw sampling the source region (normalized, so the source is measured in
    // destination texels).
    const kx = dw / sw,
        ky = dh / sh;
    copyWindowToTexture(gpu, src.texture, src.width * kx, src.height * ky, dst.texture, dst.level, dst.layer, dx0, dy0, sx0 * kx, sy0 * ky, dw, dh, null, {
        level: src.level,
        layer: src.layer,
        bottomUp: true
    }, filter);
    return true;
}

// A multisample renderbuffer's resolve: each texel the mean of its samples, in linear light like the window's resolve
// (SurfaceTargets resolves through an sRGB view), so anti-aliased edges look the same with post-processing on.
// Values above 1 (a float capture) follow the same curve.
const resolvePrograms = new WeakMap<GPUDevice, Map<string, GPURenderPipeline>>();

const resolveVertex = `
struct Resolve { map: vec4f }
@group(0) @binding(0) var<uniform> resolve: Resolve;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}`;

const resolveColour = `
@group(0) @binding(1) var samples: texture_multisampled_2d<f32>;
fn toLinear(c: vec3f) -> vec3f {
    let v = max(c, vec3f(0));
    return select(pow((v + 0.055) / 1.055, vec3f(2.4)), v / 12.92, v <= vec3f(0.04045));
}
fn fromLinear(l: vec3f) -> vec3f {
    return select(1.055 * pow(l, vec3f(1.0 / 2.4)) - 0.055, l * 12.92, l <= vec3f(0.0031308));
}
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // Source and destination both keep GL rows bottom-up: the source texel under this one's centre, scaled by map.xy
    // (1 when both images have the same scale) and offset by map.zw.
    let texel = vec2i(floor(position.xy * resolve.map.xy + resolve.map.zw));
    let count = i32(textureNumSamples(samples));
    var rgb = vec3f(0);
    var alpha = 0.0;
    for (var i = 0; i < count; i++) {
        let s = textureLoad(samples, texel, i);
        rgb += toLinear(s.rgb);
        alpha += s.a;
    }
    return vec4f(fromLinear(rgb / f32(count)), alpha / f32(count));
}`;

/** GL_EXT_framebuffer_blit preserves individual depth samples on a multisample copy and selects one on a resolve. */
function resolveDepth(srcSamples: number, dstSamples: number): string {
    const perSample = srcSamples > 1 && dstSamples > 1;
    return `
@group(0) @binding(1) var depths: ${srcSamples > 1 ? 'texture_depth_multisampled_2d' : 'texture_depth_2d'};
@fragment fn fragment(@builtin(position) position: vec4f${perSample ? ', @builtin(sample_index) sampleIndex: u32' : ''}) -> @builtin(frag_depth) f32 {
    let texel = vec2i(floor((floor(position.xy) + 0.5) * resolve.map.xy + resolve.map.zw));
    return textureLoad(depths, texel, ${perSample ? 'i32(sampleIndex)' : '0'});
}`;
}

/**
 * Blits depth or resolves multisampled colour into texels (dstX, dstY, width, height) of `dest`: destination texel centre p reads
 * source texel floor(p * ratio + offset).
 */
function resolveRegion(
    gpu: GpuDevice,
    source: AttachmentRegion,
    dest: AttachmentRegion,
    ratioX: number,
    ratioY: number,
    offsetX: number,
    offsetY: number,
    dstX: number,
    dstY: number,
    width: number,
    height: number
): void {
    const device = gpu.device;
    let byFormat = resolvePrograms.get(device);
    if (!byFormat) resolvePrograms.set(device, (byFormat = new Map()));
    const { format, sampleCount } = dest.texture;
    const depth = format === DEPTH_FORMAT;
    const key = format + '/' + source.texture.sampleCount + '/' + sampleCount;
    let pipeline = byFormat.get(key);
    if (!pipeline) {
        const code = resolveVertex + (depth ? resolveDepth(source.texture.sampleCount, sampleCount) : resolveColour);
        const module = device.createShaderModule({ label: 'gl-blit-resolve', code });
        pipeline = device.createRenderPipeline({
            label: 'gl-blit-resolve',
            layout: 'auto',
            vertex: { module, entryPoint: 'vertex' },
            multisample: { count: sampleCount },
            fragment: { module, entryPoint: 'fragment', targets: depth ? [] : [{ format }] },
            depthStencil: depth ? { format, depthCompare: 'always', depthWriteEnabled: true } : undefined
        });
        byFormat.set(key, pipeline);
    }
    const data = Float32Array.of(ratioX, ratioY, offsetX, offsetY);
    const slot = gpu.uniform(new Uint8Array(data.buffer));
    const group = device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
            { binding: 0, resource: { buffer: slot.buffer, offset: slot.offset, size: data.byteLength } },
            { binding: 1, resource: source.texture.createView({ dimension: '2d', baseMipLevel: source.level, mipLevelCount: 1, baseArrayLayer: source.layer, arrayLayerCount: 1 }) }
        ]
    });
    gpu.endPass();
    const view = dest.texture.createView({ dimension: '2d', baseMipLevel: dest.level, mipLevelCount: 1, baseArrayLayer: dest.layer, arrayLayerCount: 1 });
    const pass = gpu.getEncoder().beginRenderPass({
        label: 'gl-blit-resolve',
        colorAttachments: depth ? [] : [{ view, loadOp: 'load', storeOp: 'store' }],
        depthStencilAttachment: depth ? { view, depthLoadOp: 'load', depthStoreOp: 'store' } : undefined
    });
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, group);
    pass.setViewport(0, 0, dest.width, dest.height, 0, 1);
    pass.setScissorRect(dstX, dstY, width, height);
    pass.draw(3);
    pass.end();
}

// glGenerateMipmapEXT: each level drawn from the one above it with bilinear filtering, which averages the four
// texels under each new one (the box filter GL drivers use).
const mipPrograms = new WeakMap<GPUDevice, Map<GPUTextureFormat, { pipeline: GPURenderPipeline; sampler: GPUSampler }>>();

const mipSource = `
@group(0) @binding(0) var above: texture_2d<f32>;
@group(0) @binding(1) var linearSampler: sampler;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(above, 0)) * 0.5;
    return textureSampleLevel(above, linearSampler, position.xy / max(floor(size), vec2f(1)), 0);
}`;

/** Fills mip levels 1..levels-1 of every layer of `texture` from level 0, on the GPU. */
export function generateMipmaps(gpu: GpuDevice, texture: GPUTexture, layers: number, levels: number): void {
    const device = gpu.device;
    let byFormat = mipPrograms.get(device);
    if (!byFormat) mipPrograms.set(device, (byFormat = new Map()));
    let program = byFormat.get(texture.format);
    if (!program) {
        const module = device.createShaderModule({ label: 'gl-generate-mipmap', code: mipSource });
        program = {
            pipeline: device.createRenderPipeline({
                label: 'gl-generate-mipmap',
                layout: 'auto',
                vertex: { module, entryPoint: 'vertex' },
                fragment: { module, entryPoint: 'fragment', targets: [{ format: texture.format }] }
            }),
            sampler: device.createSampler({ minFilter: 'linear', magFilter: 'linear', addressModeU: 'clamp-to-edge', addressModeV: 'clamp-to-edge' })
        };
        byFormat.set(texture.format, program);
    }
    const { pipeline, sampler } = program;
    gpu.endPass();
    const encoder = gpu.getEncoder();
    const view = (level: number, layer: number): GPUTextureView => texture.createView({ dimension: '2d', baseMipLevel: level, mipLevelCount: 1, baseArrayLayer: layer, arrayLayerCount: 1 });
    for (let layer = 0; layer < layers; layer++) {
        for (let level = 1; level < Math.min(levels, texture.mipLevelCount); level++) {
            const group = device.createBindGroup({
                layout: pipeline.getBindGroupLayout(0),
                entries: [
                    { binding: 0, resource: view(level - 1, layer) },
                    { binding: 1, resource: sampler }
                ]
            });
            const pass = encoder.beginRenderPass({ label: 'gl-generate-mipmap', colorAttachments: [{ view: view(level, layer), loadOp: 'clear', clearValue: [0, 0, 0, 0], storeOp: 'store' }] });
            pass.setPipeline(pipeline);
            pass.setBindGroup(0, group);
            pass.draw(3);
            pass.end();
        }
    }
}

// The same for a 3D texture: each new texel averages the 2x2x2 block above it, one trilinear sample at its centre.
const mip3dPrograms = new WeakMap<GPUDevice, Map<GPUTextureFormat, { pipeline: GPURenderPipeline; sampler: GPUSampler }>>();

const mip3dSource = `
struct Slice { r: vec4f }
@group(0) @binding(0) var above: texture_3d<f32>;
@group(0) @binding(1) var linearSampler: sampler;
@group(0) @binding(2) var<uniform> slice: Slice;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = max(floor(vec2f(textureDimensions(above, 0).xy) * 0.5), vec2f(1));
    return textureSampleLevel(above, linearSampler, vec3f(position.xy / size, slice.r.x), 0);
}`;

/** Fills mip levels 1..levels-1 of a 3D texture from level 0, on the GPU, a depth slice per pass. */
export function generateMipmaps3d(gpu: GpuDevice, texture: GPUTexture, levels: number): void {
    const device = gpu.device;
    let byFormat = mip3dPrograms.get(device);
    if (!byFormat) mip3dPrograms.set(device, (byFormat = new Map()));
    let program = byFormat.get(texture.format);
    if (!program) {
        const module = device.createShaderModule({ label: 'gl-generate-mipmap-3d', code: mip3dSource });
        program = {
            pipeline: device.createRenderPipeline({
                label: 'gl-generate-mipmap-3d',
                layout: 'auto',
                vertex: { module, entryPoint: 'vertex' },
                fragment: { module, entryPoint: 'fragment', targets: [{ format: texture.format }] }
            }),
            sampler: device.createSampler({ minFilter: 'linear', magFilter: 'linear', addressModeU: 'clamp-to-edge', addressModeV: 'clamp-to-edge', addressModeW: 'clamp-to-edge' })
        };
        byFormat.set(texture.format, program);
    }
    const { pipeline, sampler } = program;
    gpu.endPass();
    const view = (level: number): GPUTextureView => texture.createView({ dimension: '3d', baseMipLevel: level, mipLevelCount: 1 });
    for (let level = 1; level < Math.min(levels, texture.mipLevelCount); level++) {
        const depth = Math.max(1, texture.depthOrArrayLayers >> level);
        const above = view(level - 1),
            target = view(level);
        for (let z = 0; z < depth; z++) {
            const slot = gpu.uniform(new Uint8Array(Float32Array.of((z + 0.5) / depth, 0, 0, 0).buffer));
            const group = device.createBindGroup({
                layout: pipeline.getBindGroupLayout(0),
                entries: [
                    { binding: 0, resource: above },
                    { binding: 1, resource: sampler },
                    { binding: 2, resource: { buffer: slot.buffer, offset: slot.offset, size: 16 } }
                ]
            });
            const pass = gpu.getEncoder().beginRenderPass({ label: 'gl-generate-mipmap-3d', colorAttachments: [{ view: target, depthSlice: z, loadOp: 'clear', clearValue: [0, 0, 0, 0], storeOp: 'store' }] });
            pass.setPipeline(pipeline);
            pass.setBindGroup(0, group);
            pass.draw(3);
            pass.end();
        }
    }
}

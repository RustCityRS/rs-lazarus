// Copied by rs-lazarus from its std/src/gpu/SurfaceTargets.ts into the RuneScape 2 (rev 615) client
// (built 2010-08-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../jvm';
import GpuDevice, { type BufferSlice, CLEAR_UNIFORM_BYTES, COLOR_FORMAT, DEPTH_FORMAT, type PassOwner } from './GpuDevice';
import DrawPass from './DrawPass';

// SurfaceTargets: a GL drawable's back colour buffer and depth buffer on WebGPU. Host code, not a Java port.
//
// - Colour: rgba8unorm with the drawable's sample count (WebGPU allows 1 or 4: AA 0 -> 1, 2 -> 4, 4 -> 4).
//   Swaps resolve into the front texture. A GL back-buffer read allocates a separate snapshot on demand.
//   Depth: depth24plus, same sample count.
// - The drawable's GLCapabilities ask for 0 alpha bits (the client never sets alpha bits), so the colour buffer has no
//   GL-visible alpha: every write keeps alpha at 1, which is what GL reads for a missing alpha channel.
// - The back buffer is preserved across swaps (GL leaves it undefined; keeping it makes frames deterministic).
// - GL window coordinates are bottom-up; GL window row y is texture row (height - 1 - y), so a GL box (x, y, w, h)
//   becomes the WebGPU rect (x, height - (y + h), w, h).
// - Supersampling (rs-lazarus): the buffers may be larger than the GL window (scaleX/scaleY > 1). GL boxes are
//   in logical (window) pixels and scale to physical ones (glLogicalBoxToRect). Unblended or alpha-blended 2D
//   drawing without depth goes to a logical-resolution UI layer, composited onto the back buffer with
//   sharpScale.wgsl before anything else reads or draws it (flushUi).
export interface Rect {
    x: number;
    y: number;
    width: number;
    height: number;
}

// The WebGPU (top-left origin) rect of a GL (bottom-left origin) box, clipped to the surface; null when empty.
// `bottomUp`: the surface keeps GL row y at row y (a framebuffer object's texture) rather than at row height - 1 - y
// (the window).
export function glBoxToRect(x: number, y: number, w: number, h: number, surfaceWidth: number, surfaceHeight: number, out?: Rect, bottomUp = false): Rect | null {
    const x0 = Math.max(0, x);
    const x1 = Math.min(surfaceWidth, x + Math.max(0, w));
    const y0gl = Math.max(0, y);
    const y1gl = Math.min(surfaceHeight, y + Math.max(0, h));
    if (x1 <= x0 || y1gl <= y0gl) return null;
    out ??= { x: 0, y: 0, width: 0, height: 0 };
    out.x = x0;
    out.y = bottomUp ? y0gl : surfaceHeight - y1gl;
    out.width = x1 - x0;
    out.height = y1gl - y0gl;
    return out;
}

// Scales a GL (bottom-left origin) logical box to physical surface pixels and converts to a WebGPU
// (top-left origin) rect clipped to the surface; null when empty. Rounding endpoints prevents 1px
// seams between adjacent logical viewports or scissor boxes.
export function glLogicalBoxToRect(
    x: number,
    y: number,
    w: number,
    h: number,
    scaleX: number,
    scaleY: number,
    surfaceWidth: number,
    surfaceHeight: number,
    out?: Rect,
    bottomUp = false
): Rect | null {
    if (w <= 0 || h <= 0) return null;
    if (scaleX === 1 && scaleY === 1) return glBoxToRect(x, y, w, h, surfaceWidth, surfaceHeight, out, bottomUp);
    const px0 = Math.round(x * scaleX);
    const py0 = Math.round(y * scaleY);
    const px1 = Math.round((x + w) * scaleX);
    const py1 = Math.round((y + h) * scaleY);
    return glBoxToRect(px0, py0, px1 - px0, py1 - py0, surfaceWidth, surfaceHeight, out, bottomUp);
}

export default class SurfaceTargets implements PassOwner {
    readonly gpu: GpuDevice;
    readonly sampleCount: number;
    readonly alphaBits: number;
    width = 0;
    height = 0;
    logicalWidth = 0;
    logicalHeight = 0;
    scaleX = 1;
    scaleY = 1;
    private back: GPUTexture | null = null;
    private colorSnapshot: GPUTexture | null = null;
    private resolveTexture: GPUTexture | null = null;
    private resolveSource: GPUTextureView | null = null;
    private resolvePasses = new WeakMap<GPUTexture, GPURenderPassDescriptor>();
    private depth: GPUTexture | null = null;
    private views: { back: GPUTextureView; depth: GPUTextureView | null } | null = null;
    private pass: DrawPass | null = null;
    // Logical-resolution 2D UI layer composited with sharpScale.wgsl when supersampling (scaleX/Y > 1).
    private uiTexture: GPUTexture | null = null;
    private uiView: GPUTextureView | null = null;
    private uiPass: DrawPass | null = null;
    private uiSampler: GPUSampler | null = null;
    private uiUniformBuffer: GPUBuffer | null = null;
    private uiBindGroup: GPUBindGroup | null = null;
    private uiBindPipeline: GPURenderPipeline | null = null;
    private readonly uiUniformData = new Float32Array(4);
    private uiLastUniformW = 0;
    private uiLastUniformH = 0;
    private uiLastUniformLW = 0;
    private uiLastUniformLH = 0;
    private uiDirty = false;
    private readonly clearParams = new Float32Array(CLEAR_UNIFORM_BYTES / 4);
    private readonly clearBytes = new Uint8Array(this.clearParams.buffer);
    private clearSlot: BufferSlice | undefined;
    // Render passes begun (diagnostics: a full clear starts a pass with loadOp 'clear').
    passesBegun = 0;
    clearQuads = 0;
    // Incremented whenever a new pass begins or a non-indexed caller mutates pass bindings.
    passEpoch = 0;
    // GL row y is buffer row y (a framebuffer object's attachments, which GL samples bottom-up as textures) rather
    // than row height - 1 - y (the window). Drawing flips clip-space y and winding, and rects keep GL's rows.
    bottomUp = false;
    // A framebuffer object owns its attachments.
    private external = false;

    constructor(
        gpu: GpuDevice,
        sampleCount: number,
        alphaBits: number,
        readonly format: GPUTextureFormat = COLOR_FORMAT
    ) {
        this.gpu = gpu;
        this.sampleCount = sampleCount;
        this.alphaBits = alphaBits;
    }

    // (Re)allocates the buffers for the surface size. New buffers start as colour (0, 0, 0, alpha) and depth 1.
    // logicalWidth/logicalHeight are the GL window's size when the buffers are supersampled.
    ensureSize(width: number, height: number, logicalWidth = width, logicalHeight = height): void {
        const lw = logicalWidth > 0 ? logicalWidth : width;
        const lh = logicalHeight > 0 ? logicalHeight : height;
        if (this.back !== null && width === this.width && height === this.height) {
            if (lw !== this.logicalWidth || lh !== this.logicalHeight) {
                this.gpu.endPass();
                this.retireUiTexture();
                this.logicalWidth = lw;
                this.logicalHeight = lh;
                this.scaleX = width / lw;
                this.scaleY = height / lh;
            }
            return;
        }
        if (width <= 0 || height <= 0) {
            throw new Error('WebGpuGL: surface has no size');
        }
        this.gpu.endPass();
        this.retireUiTexture();
        for (const t of [this.back, this.resolveTexture, this.depth, this.colorSnapshot]) {
            if (t !== null) {
                this.gpu.retire(t);
            }
        }
        this.colorSnapshot = null;
        const device = this.gpu.device;
        const msaa = this.sampleCount > 1;
        this.back = device.createTexture({
            label: 'gl-back',
            size: { width, height },
            format: this.format,
            viewFormats: msaa && this.format === COLOR_FORMAT ? ['rgba8unorm-srgb'] : [],
            sampleCount: this.sampleCount,
            usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_SRC | GPUTextureUsage.COPY_DST
        });
        // The GL window resolves RGB in linear light. Keep ordinary drawing and blending in the
        // window's byte format, then use sRGB views for the hardware resolve (alpha stays linear).
        this.resolveSource = msaa ? this.back.createView({ format: this.resolveFormat }) : null;
        this.resolveTexture = null;
        this.resolvePasses = new WeakMap();
        this.depth = device.createTexture({
            label: 'gl-depth',
            size: { width, height },
            format: DEPTH_FORMAT,
            sampleCount: this.sampleCount,
            usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING
        });
        this.views = { back: this.back.createView(), depth: this.depth.createView() };
        this.width = width;
        this.height = height;
        this.logicalWidth = lw;
        this.logicalHeight = lh;
        this.scaleX = width / lw;
        this.scaleY = height / lh;
        this.beginPass({ r: 0, g: 0, b: 0, a: this.alphaBits === 0 ? 1 : 0 }, 1);
    }

    /**
     * Makes this a framebuffer object's target: draws go to `colorView` (of `color`) and `depthView`, at width x
     * height, bottom-up, at this target's sample count (a multisample renderbuffer's 4, resolved only by
     * glBlitFramebufferEXT). The GL size is logicalWidth x logicalHeight: a supersampled render target (TextureObject
     * setRenderScale) is drawn at its storage size like the window. A color-only FBO has no depth test or storage.
     */
    adoptAttachments(
        color: GPUTexture,
        colorView: GPUTextureView,
        depth: GPUTexture | null,
        depthView: GPUTextureView | null,
        width: number,
        height: number,
        logicalWidth = width,
        logicalHeight = height
    ): void {
        this.gpu.endPass();
        this.external = true;
        this.bottomUp = true;
        if (this.colorSnapshot !== null && this.back !== color) {
            this.gpu.retire(this.colorSnapshot);
            this.colorSnapshot = null;
        }
        this.back = color;
        this.depth = depth;
        this.views = { back: colorView, depth: depthView };
        // A multisample attachment resolves into a snapshot of this object's own for reads (glCopyPixels).
        if (this.resolveTexture !== null) {
            this.gpu.retire(this.resolveTexture);
        }
        this.resolveSource = this.sampleCount > 1 ? colorView : null;
        this.resolveTexture = null;
        this.resolvePasses = new WeakMap();
        this.width = width;
        this.height = height;
        if (logicalWidth !== this.logicalWidth || logicalHeight !== this.logicalHeight) {
            this.retireUiTexture();
        }
        this.logicalWidth = logicalWidth;
        this.logicalHeight = logicalHeight;
        this.scaleX = width / logicalWidth;
        this.scaleY = height / logicalHeight;
    }

    /** The GL framebuffer has storage for depth testing and depth writes. */
    get hasDepth(): boolean {
        return this.depth !== null;
    }

    // Starts a render pass on the frame encoder. A null clear value loads the attachment's contents.
    beginPass(color: GPUColorDict | null, depth: number | null): DrawPass {
        const views = this.views;
        if (views === null) {
            throw new Error('WebGpuGL: drawable has no buffers yet');
        }
        if (color !== null) {
            // A full color clear discards any pending 2D UI layer contents.
            if (this.uiPass !== null) {
                this.uiPass.end();
                this.uiPass = null;
            }
            this.uiDirty = false;
        } else if (this.uiDirty || this.uiPass !== null) {
            this.flushUi();
        }
        const encoder = this.gpu.claimPass(this);
        if (this.pass !== null) {
            this.pass.end();
            this.pass = null;
        }
        const descriptor: GPURenderPassDescriptor = {
            label: 'gl-pass',
            colorAttachments: [
                {
                    view: views.back,
                    loadOp: color === null ? 'load' : 'clear',
                    clearValue: color ?? undefined,
                    storeOp: 'store'
                }
            ],
            depthStencilAttachment: views.depth === null ? undefined : {
                view: views.depth,
                depthLoadOp: depth === null ? 'load' : 'clear',
                depthClearValue: depth ?? undefined,
                depthStoreOp: 'store'
            }
        };
        const native = encoder.beginRenderPass(descriptor);
        this.pass = new DrawPass(native);
        this.passesBegun++;
        this.passEpoch++;
        return this.pass;
    }

    // The open pass, or a new one that loads both attachments.
    currentPass(): DrawPass {
        if (this.uiDirty || this.uiPass !== null) {
            this.flushUi();
        }
        return this.pass ?? this.beginPass(null, null);
    }

    private retireUiTexture(): void {
        if (this.uiTexture !== null) {
            this.gpu.retire(this.uiTexture);
            this.uiTexture = null;
            this.uiView = null;
            this.uiBindGroup = null;
            this.uiBindPipeline = null;
        }
        this.uiDirty = false;
    }

    // Opens or continues a 1:1 logical-resolution 2D UI render pass (premultiplied transparent clear on first draw).
    uiCurrentPass(): DrawPass {
        if (this.uiPass !== null) {
            return this.uiPass;
        }
        const encoder = this.gpu.claimPass(this);
        if (this.pass !== null) {
            this.pass.end();
            this.pass = null;
        }
        const lw = this.logicalWidth;
        const lh = this.logicalHeight;
        if (this.uiTexture === null || this.uiTexture.width !== lw || this.uiTexture.height !== lh) {
            this.retireUiTexture();
            this.uiTexture = this.gpu.device.createTexture({
                label: 'gl-ui-layer',
                size: { width: lw, height: lh },
                format: COLOR_FORMAT,
                usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING
            });
            this.uiView = this.uiTexture.createView();
        }
        const native = encoder.beginRenderPass({
            label: 'gl-ui-pass',
            colorAttachments: [
                {
                    view: this.uiView!,
                    loadOp: this.uiDirty ? 'load' : 'clear',
                    clearValue: { r: 0, g: 0, b: 0, a: 0 },
                    storeOp: 'store'
                }
            ]
        });
        this.uiDirty = true;
        this.uiPass = new DrawPass(native);
        this.passesBegun++;
        return this.uiPass;
    }

    // Composites the logical-resolution 2D UI layer onto the supersampled 3D back buffer with sharpScale.wgsl.
    flushUi(): void {
        if (!this.uiDirty && this.uiPass === null) {
            return;
        }
        if (this.uiPass !== null) {
            this.uiPass.end();
            this.uiPass = null;
        }
        if (!this.uiDirty || this.uiTexture === null || this.uiView === null) {
            return;
        }
        this.uiDirty = false;
        const device = this.gpu.device;
        const pipeline = this.gpu.uiCompositePipeline(this.sampleCount, this.alphaBits, this.format, this.hasDepth);
        if (this.uiSampler === null) {
            this.uiSampler = device.createSampler({
                label: 'gl-ui-sampler',
                magFilter: 'linear',
                minFilter: 'linear',
                addressModeU: 'clamp-to-edge',
                addressModeV: 'clamp-to-edge'
            });
        }
        if (this.uiUniformBuffer === null) {
            this.uiUniformBuffer = device.createBuffer({
                label: 'gl-ui-uniforms',
                size: 16,
                usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST
            });
            this.uiBindGroup = null;
        }
        if (this.uiLastUniformW !== this.width || this.uiLastUniformH !== this.height || this.uiLastUniformLW !== this.logicalWidth || this.uiLastUniformLH !== this.logicalHeight) {
            this.uiLastUniformW = this.width;
            this.uiLastUniformH = this.height;
            this.uiLastUniformLW = this.logicalWidth;
            this.uiLastUniformLH = this.logicalHeight;
            this.uiUniformData[0] = this.logicalWidth;
            this.uiUniformData[1] = this.logicalHeight;
            this.uiUniformData[2] = this.width;
            this.uiUniformData[3] = this.height;
            device.queue.writeBuffer(this.uiUniformBuffer, 0, this.uiUniformData);
        }
        if (this.uiBindGroup === null || this.uiBindPipeline !== pipeline) {
            this.uiBindGroup = device.createBindGroup({
                layout: pipeline.getBindGroupLayout(0),
                entries: [
                    { binding: 0, resource: this.uiSampler },
                    { binding: 1, resource: this.uiView },
                    { binding: 2, resource: { buffer: this.uiUniformBuffer } }
                ]
            });
            this.uiBindPipeline = pipeline;
        }
        const pass = this.currentPass();
        this.passEpoch++;
        pass.setPipeline(pipeline);
        pass.setBindGroup(0, this.uiBindGroup);
        pass.setViewport(0, 0, this.width, this.height, 0, 1);
        pass.setScissorRect(0, 0, this.width, this.height);
        pass.draw(3);
    }

    // PassOwner: ends the open pass (called by GpuDevice before a copy, a submit or another owner's pass).
    endPass(): void {
        if (this.uiPass !== null) {
            this.uiPass.end();
            this.uiPass = null;
        }
        if (this.pass !== null) {
            this.pass.end();
            this.pass = null;
        }
        this.gpu.releasePass(this);
    }

    // Frees the buffers (the drawable was unrealized). Encoded work that uses them is submitted first by the retire
    // mechanism: they are destroyed only after the next submit.
    dispose(): void {
        if (this.pass !== null || this.uiPass !== null) {
            this.gpu.endPass();
        }
        this.retireUiTexture();
        if (this.colorSnapshot !== null) {
            this.gpu.retire(this.colorSnapshot);
            this.colorSnapshot = null;
        }
        if (this.uiUniformBuffer !== null) {
            this.gpu.retire(this.uiUniformBuffer);
            this.uiUniformBuffer = null;
        }
        this.uiSampler = null;
        this.uiLastUniformW = this.uiLastUniformH = this.uiLastUniformLW = this.uiLastUniformLH = 0;
        if (this.external) {
            if (this.resolveTexture) {
                this.gpu.retire(this.resolveTexture);
            }
        } else {
            for (const t of [this.back, this.resolveTexture, this.depth]) {
                if (t !== null) {
                    this.gpu.retire(t);
                }
            }
        }
        this.back = this.resolveTexture = this.depth = null;
        this.views = this.resolveSource = null;
        this.resolvePasses = new WeakMap();
        this.clearSlot = undefined;
        this.width = this.height = 0;
        this.logicalWidth = this.logicalHeight = 0;
        this.scaleX = this.scaleY = 1;
    }

    // A clear honouring a scissor rect and the masks (shaders/clear.wgsl).
    clearQuad(rect: Rect, color: Float32Array, depth: number, colorWrite: number, depthWrite: boolean): void {
        const pass = this.currentPass();
        this.passEpoch++;
        const params = this.clearParams;
        params[0] = color[0];
        params[1] = color[1];
        params[2] = color[2];
        params[3] = color[3];
        params[4] = depth;
        const slot = this.gpu.uniform(this.clearBytes, this.clearSlot);
        this.clearSlot = slot;
        pass.setPipeline(this.gpu.clearPipeline(this.sampleCount, colorWrite, depthWrite, this.format, this.hasDepth));
        pass.setBindGroup(0, this.gpu.clearBindGroup(slot.buffer), slot.offset);
        pass.setViewport(0, 0, this.width, this.height, 0, 1);
        pass.setScissorRect(rect.x, rect.y, rect.width, rect.height);
        pass.draw(3);
        // Later draws set their own viewport and scissor; restore the full rect for anything that does not.
        pass.setScissorRect(0, 0, this.width, this.height);
        this.clearQuads++;
    }

    /** Direct3D swap-chain back buffer as a StretchRect destination, before presentation resolves it. */
    get backTexture(): GPUTexture {
        if (!this.back) {
            throw new Error('WebGpuGL: drawable has no color buffer');
        }
        return this.back;
    }

    /** A draw that samples its colour attachment must see the pixels written before that draw. */
    colorForSampling(drawToUi: boolean): GPUTexture {
        this.flushUi();
        const source = this.backTexture;
        if (drawToUi) {
            // Writes go to the separate logical-resolution UI texture.
            return source;
        }
        const copy = this.colorSnapshot ??= this.gpu.device.createTexture({
            label: 'gl-color-snapshot',
            size: [source.width, source.height, source.depthOrArrayLayers],
            dimension: source.dimension,
            mipLevelCount: source.mipLevelCount,
            format: source.format,
            usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING
        });
        this.gpu.endPass();
        const encoder = this.gpu.getEncoder();
        // The attachment selects one image, but the sampler view can read the entire mip chain and all faces.
        for (let level = 0; level < source.mipLevelCount; level++) {
            encoder.copyTextureToTexture({ texture: source, mipLevel: level }, { texture: copy, mipLevel: level }, {
                width: Math.max(1, source.width >> level),
                height: Math.max(1, source.height >> level),
                depthOrArrayLayers: source.dimension === '3d' ? Math.max(1, source.depthOrArrayLayers >> level) : source.depthOrArrayLayers
            });
        }
        return copy;
    }

    get backView(): GPUTextureView {
        return requireNonNull(this.views).back;
    }

    // The window resolves rgba8 through sRGB views (linear light); a framebuffer object's renderbuffer has no sRGB view.
    private get resolveFormat(): GPUTextureFormat {
        return this.format === COLOR_FORMAT && !this.external ? 'rgba8unorm-srgb' : this.format;
    }

    private resolveInto(source: GPUTextureView, target: GPUTexture): void {
        let pass = this.resolvePasses.get(target);
        if (!pass) {
            pass = {
                label: 'gl-resolve',
                colorAttachments: [{ view: source, resolveTarget: target.createView({ format: this.resolveFormat }), loadOp: 'load', storeOp: 'store' }]
            };
            this.resolvePasses.set(target, pass);
        }
        this.gpu.getEncoder().beginRenderPass(pass).end();
    }

    // GL reads of the multisampled back buffer need their own snapshot because the
    // window's front buffer must keep the last swap until the next one.
    resolved(): GPUTexture {
        this.flushUi();
        const back = this.backTexture;
        this.gpu.endPass();
        if (!this.resolveSource) {
            return back;
        }
        this.resolveTexture ??= this.gpu.device.createTexture({
            label: 'gl-back-resolve',
            size: { width: this.width, height: this.height },
            format: this.format,
            viewFormats: this.format === COLOR_FORMAT && !this.external ? ['rgba8unorm-srgb'] : [],
            usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_SRC
        });
        this.resolveInto(this.resolveSource, this.resolveTexture);
        return this.resolveTexture;
    }

    // A multisampled swap can resolve directly into the persistent front buffer.
    copyTo(front: GPUTexture): void {
        this.flushUi();
        this.gpu.endPass();
        if (this.resolveSource) {
            this.resolveInto(this.resolveSource, front);
        } else {
            this.gpu.getEncoder().copyTextureToTexture({ texture: this.backTexture }, { texture: front }, { width: this.width, height: this.height });
        }
    }

    // ----- diagnostics (tests): read the buffers back ------------------------------------------------------------

    // RGBA bytes of the back buffer, top row first (GL row height-1 first). Submits the pending work.
    async readBack(): Promise<Uint8Array> {
        return readTexture(this.gpu, this.resolved(), this.width, this.height);
    }

    // Depth values of the back buffer (sample 0), top row first. Submits the pending work.
    async readDepth(): Promise<Float32Array> {
        const depth = this.depth;
        if (!depth) {
            throw new Error('WebGpuGL: framebuffer has no depth attachment');
        }
        this.gpu.endPass();
        const device = this.gpu.device;
        const count = this.width * this.height;
        const out = device.createBuffer({ size: count * 4, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC });
        const size = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
        device.queue.writeBuffer(size, 0, Uint32Array.of(this.width, this.height, 0, 0));
        const pipeline = this.gpu.depthReadPipeline(this.sampleCount > 1);
        const group = device.createBindGroup({
            layout: pipeline.getBindGroupLayout(0),
            entries: [
                { binding: 0, resource: depth.createView() },
                { binding: 1, resource: { buffer: out } },
                { binding: 2, resource: { buffer: size } }
            ]
        });
        const encoder = this.gpu.getEncoder();
        const pass = encoder.beginComputePass();
        pass.setPipeline(pipeline);
        pass.setBindGroup(0, group);
        pass.dispatchWorkgroups(Math.ceil(this.width / 8), Math.ceil(this.height / 8));
        pass.end();
        const staging = device.createBuffer({ size: count * 4, usage: GPUBufferUsage.COPY_DST | GPUMapMode.READ });
        encoder.copyBufferToBuffer(out, 0, staging, 0, count * 4);
        this.gpu.retire(out);
        this.gpu.retire(size);
        this.gpu.submit();
        await staging.mapAsync(GPUMapMode.READ);
        const values = new Float32Array(staging.getMappedRange()).slice();
        staging.destroy();
        return values;
    }
}

// RGBA bytes of a single-sample rgba8unorm/bgra8unorm texture, top row first, as stored. Submits the pending work.
export async function readTexture(gpu: GpuDevice, texture: GPUTexture, width: number, height: number): Promise<Uint8Array> {
    gpu.endPass();
    const device = gpu.device;
    const pitch = Math.ceil((width * 4) / 256) * 256;
    const staging = device.createBuffer({ size: pitch * height, usage: GPUBufferUsage.COPY_DST | GPUMapMode.READ });
    gpu.getEncoder().copyTextureToBuffer({ texture }, { buffer: staging, bytesPerRow: pitch }, { width, height });
    gpu.submit();
    await staging.mapAsync(GPUMapMode.READ);
    const mapped = new Uint8Array(staging.getMappedRange());
    const out = new Uint8Array(width * height * 4);
    for (let y = 0; y < height; y++) out.set(mapped.subarray(y * pitch, y * pitch + width * 4), y * width * 4);
    staging.destroy();
    return out;
}

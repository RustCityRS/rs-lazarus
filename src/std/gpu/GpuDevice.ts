// Copied by rs-lazarus from its std/src/gpu/GpuDevice.ts into the RuneScape 2 (rev 735) client
// (built 2012-09-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import clearWgsl from '../wgsl/clear.wgsl' with { type: 'text' };
import depthReadWgsl from '../wgsl/depthRead.wgsl' with { type: 'text' };
import presentWgsl from '../wgsl/present.wgsl' with { type: 'text' };
import sharpScaleWgsl from '../wgsl/sharpScale.wgsl' with { type: 'text' };
import { type SamplerKey, samplerDescriptor, samplerKeyString } from './TextureObject';

// GpuDevice: the one GPUDevice of the page. Host code, not a Java port.
//
// requestAdapter/requestDevice are async while toolkit initialization is synchronous, so the host acquires the
// device before the game loop starts (GpuDevice.acquire) and createContext/makeCurrent then succeed synchronously.
// Without a device the host leaves the WebGPU GLDrawableFactory unregistered so the client falls back to software.
//
// It also owns what every drawable and GL object on the device shares: the command encoder of the current submission,
// the current render pass (one at a time, with its owner), the submission epoch that buffer renaming keys on, deferred
// destruction of retired GPU resources, a per-submission uniform ring, and the pipeline and sampler caches.
export interface PassOwner {
    // Called when another owner (or a submit) needs the encoder: the owner ends its pass.
    endPass(): void;
}

const UNIFORM_CHUNK = 64 * 1024;
const UNIFORM_ALIGN = 256;
const UPLOAD_PAGE_SIZE = 1024 * 1024;
const MAX_UPLOAD_PAGES = 10;
const MIN_POOL_BUFFER_SIZE = 256;
const MAX_POOL_BUFFER_SIZE = 4 * 1024 * 1024;
const MAX_POOL_PER_BUCKET = 8;
const MAX_POOL_TOTAL_BYTES = 16 * 1024 * 1024;

export interface BufferSlice {
    buffer: GPUBuffer;
    offset: number;
}

export function poolBucketSize(minSize: number): number {
    if (minSize <= MIN_POOL_BUFFER_SIZE) return MIN_POOL_BUFFER_SIZE;
    return 1 << (32 - Math.clz32(minSize - 1));
}

interface DrawUpload {
    readonly page: GPUBuffer | null;
    bytes: Uint8Array<ArrayBuffer>;
    length: number;
}

export const DEPTH_FORMAT: GPUTextureFormat = 'depth24plus';
export const COLOR_FORMAT: GPUTextureFormat = 'rgba8unorm';
export const CLEAR_UNIFORM_BYTES = 32;

export default class GpuDevice {
    private static active: GpuDevice | null = null;
    readonly device: GPUDevice;
    readonly canvasFormat: GPUTextureFormat;
    lost = false;
    lostMessage = '';
    // Incremented by every submit. A resource referenced in the current epoch is in the unsubmitted encoder.
    epoch = 0;
    private encoder: GPUCommandEncoder | null = null;
    private passOwner: PassOwner | null = null;
    private readonly retired: (GPUTexture | GPUBuffer)[] = [];
    private readonly pendingRecycle: GPUBuffer[] = [];
    private readonly bufferPool = new Map<number, GPUBuffer[]>();
    private poolBytes = 0;
    private readonly streamChunks: GPUBuffer[] = [];
    private streamChunk = 0;
    private streamOffset = 0;
    private readonly streamBytes = new WeakMap<GPUBuffer, Uint8Array<ArrayBuffer>>();
    private readonly pendingStreams = new Map<GPUBuffer, DrawUpload>();
    private lastStreamBuffer: GPUBuffer | null = null;
    private lastStreamUpload: DrawUpload | null = null;
    private readonly uploadPages = new Set<GPUBuffer>();
    private readonly readyUploads: DrawUpload[] = [];
    private readonly submitListeners = new Set<() => void>();
    private readonly uniformChunks: GPUBuffer[] = [];
    private uniformChunk = 0;
    private uniformOffset = 0;
    private readonly pipelines = new Map<string, GPURenderPipeline>();
    private readonly computePipelines = new Map<string, GPUComputePipeline>();
    private readonly samplers = new Map<string, GPUSampler>();
    private uniformAlignment?: number;
    private clearLayout: GPUBindGroupLayout | null = null;
    private readonly clearBindGroups = new Map<GPUBuffer, GPUBindGroup>();

    constructor(device: GPUDevice, canvasFormat: GPUTextureFormat) {
        this.device = device;
        this.canvasFormat = canvasFormat;
        device.lost.then(
            info => {
                this.lost = true;
                this.lostMessage = info.message;
                this.releaseResources(true);
            },
            () => { }
        );
    }

    get uniformOffsetAlignment(): number {
        return (this.uniformAlignment ??= this.device.limits.minUniformBufferOffsetAlignment);
    }

    private releaseResources(destroyed: boolean): void {
        this.lastStreamBuffer = null;
        this.lastStreamUpload = null;
        if (destroyed || this.lost) {
            this.passOwner = null;
            this.encoder = null;
            this.pendingStreams.clear();
            this.releaseUploadPages();
            this.destroyRetired();
            for (const buf of this.pendingRecycle) {
                buf.destroy();
            }
            this.pendingRecycle.length = 0;
            this.destroyBufferPool();
            for (const chunk of this.uniformChunks) {
                chunk.destroy();
            }
            for (const chunk of this.streamChunks) {
                chunk.destroy();
            }
        } else {
            for (const chunk of this.uniformChunks) {
                this.retire(chunk);
            }
            for (const chunk of this.streamChunks) {
                this.retire(chunk);
            }
            for (const buf of this.pendingRecycle) {
                this.retire(buf);
            }
            this.pendingRecycle.length = 0;
            this.releaseUploadPages();
            this.flushRetired();
            this.destroyBufferPool();
        }
        for (const fn of this.submitListeners) {
            fn();
        }
        this.submitListeners.clear();
        this.uniformChunks.length = 0;
        this.uniformChunk = 0;
        this.uniformOffset = 0;
        this.streamChunks.length = 0;
        this.streamChunk = 0;
        this.streamOffset = 0;
        this.pipelines.clear();
        this.computePipelines.clear();
        this.samplers.clear();
        this.clearBindGroups.clear();
        this.clearLayout = null;
    }

    private destroyBufferPool(): void {
        for (const bucket of this.bufferPool.values()) {
            for (const buf of bucket) {
                buf.destroy();
            }
        }
        this.bufferPool.clear();
        this.poolBytes = 0;
    }

    addSubmitListener(fn: () => void): void {
        this.submitListeners.add(fn);
    }

    removeSubmitListener(fn: () => void): void {
        this.submitListeners.delete(fn);
    }

    // Boot-time acquisition. Returns null (and installs nothing) when WebGPU or an adapter is unavailable.
    static async acquire(gpu: GPU | null | undefined = (globalThis as { navigator?: { gpu?: GPU } }).navigator?.gpu, options: GPURequestAdapterOptions = { powerPreference: 'high-performance' }): Promise<GpuDevice | null> {
        if (gpu === null || gpu === undefined) {
            return null;
        }
        const adapter = await gpu.requestAdapter(options);
        if (adapter === null) {
            return null;
        }
        // GL float textures can be filtered and attached to a framebuffer with blending enabled.
        const floatFeatures: GPUFeatureName[] = ['float32-filterable', 'float32-blendable'];
        const device = await adapter.requestDevice({ requiredFeatures: floatFeatures.every(f => adapter.features.has(f)) ? floatFeatures : [] });
        let format: GPUTextureFormat = 'bgra8unorm';
        try {
            format = gpu.getPreferredCanvasFormat();
        } catch {
            // headless GPU objects may not implement it
        }
        return GpuDevice.install(device, format);
    }

    // Installs an already acquired device as the page's device (the host after acquire, tests directly).
    static install(device: GPUDevice, canvasFormat: GPUTextureFormat = 'bgra8unorm'): GpuDevice {
        GpuDevice.uninstall();
        const d = new GpuDevice(device, canvasFormat);
        GpuDevice.active = d;
        return d;
    }

    static current(): GpuDevice | null {
        return GpuDevice.active;
    }

    static uninstall(): void {
        GpuDevice.active?.releaseResources(false);
        GpuDevice.active = null;
    }

    // ----- encoder, passes, submission ----------------------------------------------------------------------------

    getEncoder(): GPUCommandEncoder {
        if (this.encoder === null) {
            this.encoder = this.device.createCommandEncoder({ label: 'gl-frame-' + this.epoch });
        }
        return this.encoder;
    }

    // Ends the current pass (whoever owns it) so the encoder can take a copy or a new pass.
    endPass(): void {
        const owner = this.passOwner;
        this.passOwner = null;
        if (owner !== null) {
            owner.endPass();
        }
    }

    // Makes `owner` the pass owner, ending another owner's pass first. The owner calls this before beginRenderPass.
    claimPass(owner: PassOwner): GPUCommandEncoder {
        if (this.passOwner !== owner) {
            this.endPass();
        }
        this.passOwner = owner;
        return this.getEncoder();
    }

    releasePass(owner: PassOwner): void {
        if (this.passOwner === owner) {
            this.passOwner = null;
        }
    }

    // Submits everything encoded so far. Retired resources are destroyed after the submit; uniform slots are reused,
    // since queue writes issued after a submit are ordered after its commands.
    submit(): void {
        this.endPass();
        let copies: GPUCommandEncoder | undefined;
        for (const [buffer, upload] of this.pendingStreams) {
            if (upload.page === null) {
                this.device.queue.writeBuffer(buffer, 0, upload.bytes.buffer, 0, upload.length);
            } else {
                upload.page.unmap();
                copies ??= this.device.createCommandEncoder({ label: 'gl-draw-uploads' });
                copies.copyBufferToBuffer(upload.page, 0, buffer, 0, upload.length);
            }
        }
        // The frame is already encoded. Submit all mapped copies ahead of its first vertex/index/uniform read.
        if (copies) {
            const commands = [copies.finish()];
            if (this.encoder !== null) {
                commands.push(this.encoder.finish());
            }
            this.device.queue.submit(commands);
            for (const upload of this.pendingStreams.values()) {
                if (upload.page !== null) {
                    this.remapUpload(upload, upload.page);
                }
            }
        } else if (this.encoder !== null) {
            this.device.queue.submit([this.encoder.finish()]);
        }
        this.encoder = null;
        this.pendingStreams.clear();
        this.lastStreamBuffer = null;
        this.lastStreamUpload = null;
        this.epoch++;
        this.destroyRetired();
        this.returnRecycledBuffers();
        for (const fn of this.submitListeners) {
            fn();
        }
        this.uniformChunk = 0;
        this.uniformOffset = 0;
        this.streamChunk = 0;
        this.streamOffset = 0;
    }

    retire(resource: GPUTexture | GPUBuffer): void {
        if (this.lost) {
            resource.destroy();
        } else {
            this.retired.push(resource);
        }
    }

    // Acquire a dedicated vertex/index GPU buffer from power-of-2 buckets when within pool range.
    acquireBuffer(minSize: number, label: string): GPUBuffer {
        const aligned = Math.max(4, (minSize + 3) & ~3);
        if (aligned <= MAX_POOL_BUFFER_SIZE) {
            const bucketSize = poolBucketSize(aligned);
            const bucket = this.bufferPool.get(bucketSize);
            if (bucket !== undefined && bucket.length > 0) {
                const reused = bucket.pop();
                if (reused !== undefined) {
                    this.poolBytes -= bucketSize;
                    return reused;
                }
            }
            return this.device.createBuffer({
                label,
                size: bucketSize,
                usage: GPUBufferUsage.VERTEX | GPUBufferUsage.INDEX | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC
            });
        }
        return this.device.createBuffer({
            label,
            size: aligned,
            usage: GPUBufferUsage.VERTEX | GPUBufferUsage.INDEX | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC
        });
    }

    // Queue a retired VBO/IBO buffer to return to its power-of-2 pool bucket after the next submit.
    recycleBuffer(buffer: GPUBuffer): void {
        if (this.lost) {
            buffer.destroy();
            return;
        }
        const size = buffer.size;
        if (size >= MIN_POOL_BUFFER_SIZE && size <= MAX_POOL_BUFFER_SIZE && (size & (size - 1)) === 0) {
            this.pendingRecycle.push(buffer);
        } else {
            this.retired.push(buffer);
        }
    }

    private returnRecycledBuffers(): void {
        const pending = this.pendingRecycle;
        for (let i = 0; i < pending.length; i++) {
            const buf = pending[i];
            const size = buf.size;
            let bucket = this.bufferPool.get(size);
            if (this.poolBytes + size <= MAX_POOL_TOTAL_BYTES && (bucket === undefined || bucket.length < MAX_POOL_PER_BUCKET)) {
                if (bucket === undefined) {
                    bucket = [];
                    this.bufferPool.set(size, bucket);
                }
                bucket.push(buf);
                this.poolBytes += size;
            } else {
                buf.destroy();
            }
        }
        pending.length = 0;
    }

    // Stream dynamic or mid-frame-renamed VBO/IBO bytes into the shared mapped upload ring.
    // Optional `align` lets vertex streams land on an exact multiple of vertex stride so
    // IndexedRenderer can fold the byte offset into baseVertex and skip redundant setVertexBuffer calls.
    stageBufferData(bytes: Uint8Array, out?: BufferSlice, align = 4): BufferSlice | null {
        const size = Math.max(4, (bytes.length + 3) & ~3);
        if (size > UPLOAD_PAGE_SIZE) {
            return null;
        }
        let at = this.streamOffset;
        if (align > 4) {
            const rem = at % align;
            if (rem !== 0) {
                at += align - rem;
            }
        }
        if (at + size > UPLOAD_PAGE_SIZE) {
            this.streamChunk++;
            at = 0;
        }
        let buffer = this.streamChunks[this.streamChunk];
        if (buffer === undefined) {
            buffer = this.device.createBuffer({
                label: 'gl-buffer-stream',
                size: UPLOAD_PAGE_SIZE,
                usage: GPUBufferUsage.VERTEX | GPUBufferUsage.INDEX | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC
            });
            this.streamChunks[this.streamChunk] = buffer;
        }
        this.streamOffset = at + size;
        this.stageDrawBytes(buffer, at, bytes, true, size);
        if (out !== undefined) {
            out.buffer = buffer;
            out.offset = at;
            return out;
        }
        return { buffer, offset: at };
    }

    get hasRetiredResources(): boolean {
        return this.retired.length !== 0 || this.pendingRecycle.length !== 0;
    }

    get hasUnsubmittedWork(): boolean {
        return this.encoder !== null || this.pendingStreams.size !== 0 || this.uniformOffset !== 0;
    }

    // On leaving HD there may never be another swap. Submit any last users before
    // destroying their resources, including commands still encoded by another drawable.
    flushRetired(): void {
        if (this.retired.length > 0 || this.pendingRecycle.length > 0) {
            this.submit();
        }
    }

    private destroyRetired(): void {
        for (const resource of this.retired) {
            resource.destroy();
        }
        this.retired.length = 0;
    }

    private queuedBytes(buffer: GPUBuffer, required: number): Uint8Array<ArrayBuffer> {
        let bytes = this.streamBytes.get(buffer);
        if (!bytes || bytes.length < required) {
            // The GPU stream reserves a whole page. Keep only the prefix actually staged on the CPU.
            const previous = bytes;
            const capacity = Math.min(buffer.size, Math.max(required, previous ? previous.length * 2 : 4096));
            bytes = new Uint8Array(capacity);
            if (previous) {
                bytes.set(previous);
            }
            this.streamBytes.set(buffer, bytes);
        }
        return bytes;
    }

    private mappedUpload(): DrawUpload | undefined {
        const ready = this.readyUploads.pop();
        if (ready) {
            return ready;
        }
        if (this.uploadPages.size >= MAX_UPLOAD_PAGES || this.lost) {
            return;
        }
        let page: GPUBuffer | undefined;
        try {
            page = this.device.createBuffer({ label: 'gl-draw-upload', size: UPLOAD_PAGE_SIZE, usage: GPUBufferUsage.MAP_WRITE | GPUBufferUsage.COPY_SRC, mappedAtCreation: true });
            const bytes = new Uint8Array(page.getMappedRange());
            this.uploadPages.add(page);
            return { page, bytes, length: 0 };
        } catch {
            page?.destroy();
            return;
        }
    }

    private remapUpload(upload: DrawUpload, page: GPUBuffer): void {
        const discard = () => {
            if (this.uploadPages.delete(page)) {
                page.destroy();
            }
        };
        // mapAsync resolves after all copies reading this page complete. A lost or uninstalled device can
        // release it while the promise is pending.
        page.mapAsync(GPUMapMode.WRITE)
            .then(() => {
                if (!this.uploadPages.has(page)) {
                    return;
                }
                upload.bytes = new Uint8Array(page.getMappedRange());
                upload.length = 0;
                this.readyUploads.push(upload);
            })
            .catch(discard);
    }

    releaseUploadPages(): void {
        // The device is shared between GL contexts. Preserve pending writes if a context or the registry
        // releases staging while another caller still owns an unsubmitted frame.
        this.lastStreamBuffer = null;
        this.lastStreamUpload = null;
        for (const [buffer, upload] of this.pendingStreams) {
            if (upload.page === null) {
                continue;
            }
            const queued = { page: null, bytes: this.queuedBytes(buffer, upload.length), length: upload.length };
            queued.bytes.set(upload.bytes.subarray(0, upload.length));
            this.pendingStreams.set(buffer, queued);
        }
        for (const page of this.uploadPages) {
            page.destroy();
        }
        this.uploadPages.clear();
        this.readyUploads.length = 0;
    }

    // Every transient slice consumed by a draw is written during this submission. Prefer a mapped page
    // for indexed streams; when all pages are in flight, retain the queue-write path for that entire buffer.
    stageDrawBytes(buffer: GPUBuffer, offset: number, source: Uint8Array | Float32Array, preferMapped = false, paddedLength?: number): void {
        let upload: DrawUpload | undefined;
        if (buffer === this.lastStreamBuffer && this.lastStreamUpload !== null) {
            upload = this.lastStreamUpload;
        } else {
            upload = this.pendingStreams.get(buffer);
        }
        const byteLength = source.byteLength;
        const totalLength = paddedLength !== undefined && paddedLength > byteLength ? paddedLength : byteLength;
        const end = offset + totalLength;
        if (upload === undefined) {
            if (preferMapped && buffer.size === UPLOAD_PAGE_SIZE) {
                upload = this.mappedUpload();
            }
            upload ??= { page: null, bytes: this.queuedBytes(buffer, end), length: 0 };
            this.pendingStreams.set(buffer, upload);
        } else if (end > upload.bytes.length && upload.page === null) {
            upload.bytes = this.queuedBytes(buffer, end);
        }
        this.lastStreamBuffer = buffer;
        this.lastStreamUpload = upload;
        const view = source instanceof Uint8Array ? source : new Uint8Array(source.buffer, source.byteOffset, byteLength);
        upload.bytes.set(view, offset);
        if (totalLength > byteLength) {
            const dst = upload.bytes;
            for (let i = offset + byteLength; i < end; i++) {
                dst[i] = 0;
            }
        }
        if (end > upload.length) {
            upload.length = end;
        }
    }

    // Client-side JOGL buffers are mutable between draws. Staged bytes are the
    // exact snapshot the earlier draw will consume, even on a mapped upload page.
    matchesDrawBytes(buffer: GPUBuffer, offset: number, source: Uint8Array, start: number, end: number): boolean {
        const upload = buffer === this.lastStreamBuffer && this.lastStreamUpload !== null ? this.lastStreamUpload : this.pendingStreams.get(buffer);
        if (!upload || offset + end - start > upload.length) {
            return false;
        }
        const bytes = upload.bytes;
        for (let i = start; i < end; i++) {
            if (source[i] !== bytes[offset++]) {
                return false;
            }
        }
        return true;
    }

    // A fresh uniform slot holding `bytes` (one slot per encoded use, so no slot is rewritten before its draw runs).
    uniform(bytes: Uint8Array<ArrayBuffer>, out?: BufferSlice): BufferSlice {
        const size = (bytes.length + UNIFORM_ALIGN - 1) & ~(UNIFORM_ALIGN - 1);
        if (this.uniformOffset + size > UNIFORM_CHUNK) {
            this.uniformChunk++;
            this.uniformOffset = 0;
        }
        while (this.uniformChunks.length <= this.uniformChunk) {
            this.uniformChunks.push(this.device.createBuffer({ label: 'gl-uniforms', size: UNIFORM_CHUNK, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }));
        }
        const buffer = this.uniformChunks[this.uniformChunk];
        const offset = this.uniformOffset;
        this.stageDrawBytes(buffer, offset, bytes, false, (bytes.length + 3) & ~3);
        this.uniformOffset += size;
        if (out !== undefined) {
            out.buffer = buffer;
            out.offset = offset;
            return out;
        }
        return { buffer, offset };
    }

    // ----- caches -------------------------------------------------------------------------------------------------

    sampler(key: SamplerKey): GPUSampler {
        const k = samplerKeyString(key);
        let s = this.samplers.get(k);
        if (s === undefined) {
            s = this.device.createSampler(samplerDescriptor(key));
            this.samplers.set(k, s);
        }
        return s;
    }

    private clearBindGroupLayout(): GPUBindGroupLayout {
        if (this.clearLayout === null) {
            this.clearLayout = this.device.createBindGroupLayout({
                label: 'gl-clear',
                entries: [{ binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: CLEAR_UNIFORM_BYTES } }]
            });
        }
        return this.clearLayout;
    }

    clearBindGroup(buffer: GPUBuffer): GPUBindGroup {
        let g = this.clearBindGroups.get(buffer);
        if (g === undefined) {
            g = this.device.createBindGroup({
                layout: this.clearBindGroupLayout(),
                entries: [{ binding: 0, resource: { buffer, offset: 0, size: CLEAR_UNIFORM_BYTES } }]
            });
            this.clearBindGroups.set(buffer, g);
        }
        return g;
    }

    // The clear-quad pipeline for (sample count, colour write, depth write). See shaders/clear.wgsl.
    clearPipeline(sampleCount: number, colorWrite: number, depthWrite: boolean, format: GPUTextureFormat = COLOR_FORMAT, hasDepth = true): GPURenderPipeline {
        const key = 'clear:' + format + ':' + sampleCount + ':' + colorWrite + ':' + (hasDepth ? depthWrite : 'color');
        let p = this.pipelines.get(key);
        if (p === undefined) {
            const module = this.device.createShaderModule({ label: 'gl-clear', code: clearWgsl });
            p = this.device.createRenderPipeline({
                label: key,
                layout: this.device.createPipelineLayout({ bindGroupLayouts: [this.clearBindGroupLayout()] }),
                vertex: { module, entryPoint: 'vs' },
                fragment: { module, entryPoint: hasDepth ? 'fs' : 'fsColor', targets: [{ format, writeMask: colorWrite }] },
                primitive: { topology: 'triangle-list', cullMode: 'none' },
                depthStencil: hasDepth ? { format: DEPTH_FORMAT, depthWriteEnabled: depthWrite, depthCompare: 'always' } : undefined,
                multisample: { count: sampleCount }
            });
            this.pipelines.set(key, p);
        }
        return p;
    }

    presentPipeline(format: GPUTextureFormat): GPURenderPipeline {
        const key = 'present:' + format;
        let p = this.pipelines.get(key);
        if (p === undefined) {
            const module = this.device.createShaderModule({ label: 'gl-present', code: presentWgsl });
            p = this.device.createRenderPipeline({
                label: key,
                layout: 'auto',
                vertex: { module, entryPoint: 'vs' },
                fragment: { module, entryPoint: 'fs', targets: [{ format }] },
                primitive: { topology: 'triangle-list' }
            });
            this.pipelines.set(key, p);
        }
        return p;
    }

    // Sharp-bilinear premultiplied-over compositor for the logical-resolution 2D UI layer onto the
    // supersampled 3D back buffer (rs-lazarus). Reuses the same sharpScale.wgsl shader as SD mode.
    uiCompositePipeline(sampleCount: number, alphaBits: number, format: GPUTextureFormat = COLOR_FORMAT, hasDepth = true): GPURenderPipeline {
        const key = 'ui-composite:' + sampleCount + ':' + alphaBits + ':' + format + ':' + hasDepth;
        let p = this.pipelines.get(key);
        if (p === undefined) {
            const module = this.device.createShaderModule({ label: 'gl-ui-composite', code: sharpScaleWgsl });
            const blend: GPUBlendState = {
                color: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
                alpha: alphaBits === 0 ? { srcFactor: 'zero', dstFactor: 'one', operation: 'add' } : { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' }
            };
            p = this.device.createRenderPipeline({
                label: key,
                layout: 'auto',
                vertex: { module, entryPoint: 'vs' },
                fragment: {
                    module,
                    entryPoint: 'fs',
                    targets: [{ format, blend }]
                },
                primitive: { topology: 'triangle-list' },
                depthStencil: hasDepth ? { format: DEPTH_FORMAT, depthWriteEnabled: false, depthCompare: 'always' } : undefined,
                multisample: { count: sampleCount }
            });
            this.pipelines.set(key, p);
        }
        return p;
    }

    depthReadPipeline(multisampled: boolean): GPUComputePipeline {
        const key = 'depth-read:' + multisampled;
        let p = this.computePipelines.get(key);
        if (p === undefined) {
            const code = multisampled ? depthReadWgsl.replace('texture_depth_2d', 'texture_depth_multisampled_2d') : depthReadWgsl;
            const module = this.device.createShaderModule({ label: key, code });
            p = this.device.createComputePipeline({ label: key, layout: 'auto', compute: { module, entryPoint: 'main' } });
            this.computePipelines.set(key, p);
        }
        return p;
    }
}

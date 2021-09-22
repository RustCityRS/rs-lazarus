// Copied by rs-lazarus from its std/src/web/scaler.ts into the Old School RuneScape (rev 200)
// client (built 2021-09-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

/// <reference path="../wgsl/wgsl.d.ts" />
import { registerCanvasPresenter, unregisterCanvasPresenter } from './awt-host';
import sharpScaleWgsl from '../wgsl/sharpScale.wgsl' with { type: 'text' };

// Minimal structural WebGPU types so `@lazarus/rt` compiles cleanly without requiring `@webgpu/types`.
interface WebGpuTextureView {
    readonly label?: string;
}
interface WebGpuTexture {
    createView(): WebGpuTextureView;
    destroy(): void;
}
interface WebGpuBuffer {
    destroy(): void;
}
interface WebGpuSampler {
    readonly label?: string;
}
interface WebGpuBindGroup {
    readonly label?: string;
}
interface WebGpuBindGroupLayout {
    readonly label?: string;
}
interface WebGpuShaderModule {
    readonly label?: string;
}
interface WebGpuRenderPipeline {
    getBindGroupLayout(index: number): WebGpuBindGroupLayout;
}
interface WebGpuRenderPassEncoder {
    setPipeline(pipeline: WebGpuRenderPipeline): void;
    setBindGroup(index: number, bindGroup: WebGpuBindGroup): void;
    draw(vertexCount: number, instanceCount?: number, firstVertex?: number, firstInstance?: number): void;
    end(): void;
}
interface WebGpuCommandEncoder {
    beginRenderPass(descriptor: {
        colorAttachments: Array<{
            view: WebGpuTextureView;
            loadOp: string;
            storeOp: string;
            clearValue?: { r: number; g: number; b: number; a: number };
        }>;
    }): WebGpuRenderPassEncoder;
    finish(): unknown;
}
interface WebGpuQueue {
    copyExternalImageToTexture(
        source: { source: HTMLCanvasElement | OffscreenCanvas },
        destination: { texture: WebGpuTexture },
        copySize: [number, number],
    ): void;
    writeBuffer(buffer: WebGpuBuffer, bufferOffset: number, data: ArrayBufferView): void;
    submit(commandBuffers: unknown[]): void;
}
interface WebGpuDevice {
    readonly queue: WebGpuQueue;
    readonly lost: Promise<unknown>;
    createShaderModule(descriptor: { code: string }): WebGpuShaderModule;
    createSampler(descriptor: {
        magFilter: string;
        minFilter: string;
        addressModeU: string;
        addressModeV: string;
    }): WebGpuSampler;
    createBuffer(descriptor: { size: number; usage: number }): WebGpuBuffer;
    createTexture(descriptor: {
        size: [number, number];
        format: string;
        usage: number;
    }): WebGpuTexture;
    createBindGroup(descriptor: {
        layout: WebGpuBindGroupLayout;
        entries: Array<{ binding: number; resource: unknown }>;
    }): WebGpuBindGroup;
    createRenderPipeline(descriptor: unknown): WebGpuRenderPipeline;
    createCommandEncoder(): WebGpuCommandEncoder;
    destroy(): void;
}
interface WebGpuAdapter {
    requestDevice(): Promise<WebGpuDevice | null>;
}
interface WebGpuCanvasContext {
    configure(config: { device: WebGpuDevice; format: string; alphaMode: string }): void;
    unconfigure?(): void;
    getCurrentTexture(): WebGpuTexture;
}
interface WebGpuNavigatorApi {
    requestAdapter(options?: { powerPreference?: string }): Promise<WebGpuAdapter | null>;
    getPreferredCanvasFormat(): string;
}

// Standard WebGPU usage flag constants
const GPU_BUFFER_USAGE_UNIFORM = 0x0040;
const GPU_BUFFER_USAGE_COPY_DST = 0x0008;
const GPU_TEXTURE_USAGE_COPY_DST = 0x0002;
const GPU_TEXTURE_USAGE_TEXTURE_BINDING = 0x0004;
const GPU_TEXTURE_USAGE_RENDER_ATTACHMENT = 0x0010;

/**
 * The GPU part of the 2D canvas upscaler: draws a source canvas into a target canvas with the
 * "Sharp" filter. Either canvas may be an OffscreenCanvas, so a client in a worker upscales there.
 * `onMode` hears whether it is upscaling (true once WebGPU is set up, false if it fails or is lost).
 */
export class SharpUpscaler {
    private readonly uniformData = new Float32Array(4);
    private gpuCtx: WebGpuCanvasContext | null = null;
    private device: WebGpuDevice | null = null;
    private pipeline: WebGpuRenderPipeline | null = null;
    private sampler: WebGpuSampler | null = null;
    private uniformBuffer: WebGpuBuffer | null = null;
    private texture: WebGpuTexture | null = null;
    private bindGroup: WebGpuBindGroup | null = null;
    private texW = 0;
    private texH = 0;
    private gpuReady = false;
    private destroyed = false;

    constructor(
        private readonly target: HTMLCanvasElement | OffscreenCanvas,
        private readonly onMode: (gpu: boolean) => void,
    ) {
    }

    get ready(): boolean {
        return this.gpuReady && this.device !== null && this.gpuCtx !== null;
    }

    async init(): Promise<void> {
        const gpu =
            typeof navigator !== 'undefined'
                ? (navigator as unknown as { gpu?: WebGpuNavigatorApi }).gpu
                : undefined;
        if (!gpu || typeof gpu.requestAdapter !== 'function') {
            return;
        }

        try {
            const adapter = await gpu.requestAdapter({ powerPreference: 'high-performance' });
            if (!adapter || this.destroyed) {
                return;
            }
            const device = await adapter.requestDevice();
            if (!device || this.destroyed) {
                device?.destroy();
                return;
            }
            const ctx = this.target.getContext('webgpu') as unknown as WebGpuCanvasContext | null;
            if (!ctx) {
                device.destroy();
                return;
            }

            const format = gpu.getPreferredCanvasFormat();
            ctx.configure({
                device,
                format,
                alphaMode: 'opaque',
            });

            const module = device.createShaderModule({ code: sharpScaleWgsl });
            const pipeline = device.createRenderPipeline({
                layout: 'auto',
                vertex: {
                    module,
                    entryPoint: 'vs',
                },
                fragment: {
                    module,
                    entryPoint: 'fs',
                    targets: [{ format }],
                },
                primitive: {
                    topology: 'triangle-list',
                },
            });

            const sampler = device.createSampler({
                magFilter: 'linear',
                minFilter: 'linear',
                addressModeU: 'clamp-to-edge',
                addressModeV: 'clamp-to-edge',
            });

            const uniformBuffer = device.createBuffer({
                size: 16,
                usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
            });

            this.gpuCtx = ctx;
            this.device = device;
            this.pipeline = pipeline;
            this.sampler = sampler;
            this.uniformBuffer = uniformBuffer;
            this.texW = 0;
            this.texH = 0;
            this.gpuReady = true;

            void device.lost.then(() => {
                if (this.device === device) {
                    this.fallbackToCpu();
                }
            });

            this.onMode(true);
        } catch {
            this.fallbackToCpu();
        }
    }

    private fallbackToCpu(): void {
        const was = this.gpuReady;
        this.gpuReady = false;
        this.texture?.destroy();
        this.texture = null;
        this.uniformBuffer?.destroy();
        this.uniformBuffer = null;
        this.bindGroup = null;
        this.pipeline = null;
        this.sampler = null;
        this.gpuCtx = null;
        this.device = null;
        this.texW = 0;
        this.texH = 0;
        if (was || !this.destroyed) {
            this.onMode(false);
        }
    }

    private ensureSourceTexture(srcW: number, srcH: number): boolean {
        const device = this.device;
        const pipeline = this.pipeline;
        const sampler = this.sampler;
        const uniformBuffer = this.uniformBuffer;
        if (!device || !pipeline || !sampler || !uniformBuffer) {
            return false;
        }

        if (this.texture !== null && this.texW === srcW && this.texH === srcH && this.bindGroup !== null) {
            return true;
        }

        this.texture?.destroy();
        const texture = device.createTexture({
            size: [srcW, srcH],
            format: 'rgba8unorm',
            usage:
                GPU_TEXTURE_USAGE_TEXTURE_BINDING |
                GPU_TEXTURE_USAGE_COPY_DST |
                GPU_TEXTURE_USAGE_RENDER_ATTACHMENT,
        });
        const bindGroup = device.createBindGroup({
            layout: pipeline.getBindGroupLayout(0),
            entries: [
                { binding: 0, resource: sampler },
                { binding: 1, resource: texture.createView() },
                { binding: 2, resource: { buffer: uniformBuffer } },
            ],
        });
        this.texture = texture;
        this.bindGroup = bindGroup;
        this.texW = srcW;
        this.texH = srcH;
        return true;
    }

    /** Draws `source` into the target, at the target's current size. */
    render(source: HTMLCanvasElement | OffscreenCanvas): void {
        const device = this.device;
        const ctx = this.gpuCtx;
        const pipeline = this.pipeline;
        const uniformBuffer = this.uniformBuffer;
        if (!device || !ctx || !pipeline || !uniformBuffer || !this.gpuReady) {
            return;
        }

        const srcW = source.width | 0;
        const srcH = source.height | 0;
        if (srcW <= 0 || srcH <= 0) {
            return;
        }
        const dstW = this.target.width | 0;
        const dstH = this.target.height | 0;
        if (dstW <= 0 || dstH <= 0) {
            return;
        }

        try {
            if (!this.ensureSourceTexture(srcW, srcH) || !this.texture || !this.bindGroup) {
                return;
            }

            device.queue.copyExternalImageToTexture(
                { source },
                { texture: this.texture },
                [srcW, srcH],
            );

            this.uniformData[0] = srcW;
            this.uniformData[1] = srcH;
            this.uniformData[2] = dstW;
            this.uniformData[3] = dstH;
            device.queue.writeBuffer(uniformBuffer, 0, this.uniformData);

            const encoder = device.createCommandEncoder();
            const pass = encoder.beginRenderPass({
                colorAttachments: [
                    {
                        view: ctx.getCurrentTexture().createView(),
                        loadOp: 'clear',
                        storeOp: 'store',
                        clearValue: { r: 0, g: 0, b: 0, a: 1 },
                    },
                ],
            });
            pass.setPipeline(pipeline);
            pass.setBindGroup(0, this.bindGroup);
            pass.draw(3, 1, 0, 0);
            pass.end();
            device.queue.submit([encoder.finish()]);
        } catch {
            this.fallbackToCpu();
        }
    }

    destroy(): void {
        this.destroyed = true;
        const dev = this.device;
        this.fallbackToCpu();
        dev?.destroy();
    }
}

/** Presents an AWT canvas directly at native device-pixel size and uses the Sharp overlay at other sizes. */
export class ScaledCanvasPresenter {
    private readonly upscaler: SharpUpscaler;
    private started = false;
    private scheduled = false;
    private visible = false;
    private destroyed = false;
    private dstW = 0;
    private dstH = 0;
    /** A display frame uses the most recent size, including resizes since the paint was queued. */
    private readonly render = (): void => {
        this.scheduled = false;
        if (!this.upscaler.ready) {
            return;
        }
        if (!this.needsScaling()) {
            this.show(false);
            return;
        }
        if (this.target.width !== this.dstW) {
            this.target.width = this.dstW;
        }
        if (this.target.height !== this.dstH) {
            this.target.height = this.dstH;
        }
        this.upscaler.render(this.source);
        this.show(this.upscaler.ready);
    };

    constructor(
        private readonly source: HTMLCanvasElement | OffscreenCanvas,
        private readonly target: HTMLCanvasElement | OffscreenCanvas,
        private readonly onMode: (visible: boolean) => void,
    ) {
        this.upscaler = new SharpUpscaler(target, (ready) => {
            if (ready) {
                this.requestFrame();
            } else {
                this.show(false);
            }
        });
    }

    /** The page layout supplies the displayed size in device pixels for either canvas host. */
    resize(width: number, height: number): void {
        this.dstW = width;
        this.dstH = height;
        this.requestFrame();
    }

    /** An AWT paint or resize presents the most recent source image on the next display frame. */
    requestFrame(): void {
        if (this.destroyed) {
            return;
        }
        if (!this.needsScaling()) {
            this.show(false);
            return;
        }
        if (!this.started) {
            this.started = true;
            void this.upscaler.init();
            return;
        }
        if (!this.upscaler.ready || this.scheduled) {
            return;
        }
        this.scheduled = true;
        if (typeof requestAnimationFrame === 'function') {
            requestAnimationFrame(this.render);
        } else {
            setTimeout(this.render, 16);
        }
    }

    /** The software canvas already supplies every display pixel at its native backing size. */
    private needsScaling(): boolean {
        const { width, height } = this.source;
        return width > 0 && height > 0 && this.dstW > 0 && this.dstH > 0 && (width !== this.dstW || height !== this.dstH);
    }

    /** The host shows the Sharp overlay only while it contains the displayed image. */
    private show(visible: boolean): void {
        if (this.visible === visible) {
            return;
        }
        this.visible = visible;
        this.onMode(visible);
    }

    /** Releases the software canvas's optional Sharp overlay when the host closes. */
    destroy(): void {
        this.destroyed = true;
        this.upscaler.destroy();
    }
}

/**
 * Baked-in revision-agnostic viewport auto-sizer + WebGPU Sharp upscaler with automatic
 * CPU Smooth (`image-rendering: auto`) fallback when WebGPU is unavailable or lost.
 * Renders no UI chrome.
 */
export class CanvasScaler {
    private readonly sourceCanvas: HTMLCanvasElement;
    private readonly wrap: HTMLDivElement;
    private readonly gpuCanvas: HTMLCanvasElement;
    private readonly abort = new AbortController();
    private readonly upscaler: ScaledCanvasPresenter;

    private resizeObserver: ResizeObserver | null = null;
    private devicePixelRatio = 1;

    constructor(sourceCanvas: HTMLCanvasElement) {
        this.sourceCanvas = sourceCanvas;

        const parent = sourceCanvas.parentElement ?? document.body;
        this.wrap = document.createElement('div');
        this.wrap.style.cssText =
            'position:relative;display:inline-block;line-height:0;background:#000;';

        this.gpuCanvas = document.createElement('canvas');
        this.gpuCanvas.setAttribute('aria-hidden', 'true');
        this.gpuCanvas.style.cssText =
            'position:absolute;inset:0;width:100%;height:100%;display:none;pointer-events:none;image-rendering:pixelated;';

        parent.insertBefore(this.wrap, sourceCanvas);
        this.wrap.appendChild(sourceCanvas);
        this.wrap.appendChild(this.gpuCanvas);

        // Ensure the source canvas has an active 2D rendering context before WebGPU's
        // copyExternalImageToTexture runs; Chrome rejects contextless canvases with OperationError.
        this.sourceCanvas.getContext('2d');

        this.upscaler = new ScaledCanvasPresenter(sourceCanvas, this.gpuCanvas, (visible) => {
            this.gpuCanvas.style.display = visible ? 'block' : 'none';
        });

        this.sourceCanvas.style.imageRendering = 'auto';
        this.applyAutoSize();

        registerCanvasPresenter(this.sourceCanvas, (resized) => {
            if (resized || this.devicePixelRatio !== (window.devicePixelRatio || 1)) {
                this.applyAutoSize();
            } else {
                this.upscaler.requestFrame();
            }
        });

        this.bindEvents();
    }

    private bindEvents(): void {
        const { signal } = this.abort;
        window.addEventListener('resize', () => this.applyAutoSize(), { signal });
        document.addEventListener('fullscreenchange', () => this.applyAutoSize(), { signal });

        if (typeof ResizeObserver !== 'undefined') {
            this.resizeObserver = new ResizeObserver(() => this.syncGpuBackingSize());
            this.resizeObserver.observe(this.sourceCanvas);
        }
    }

    private applyAutoSize(): void {
        this.devicePixelRatio = window.devicePixelRatio || 1;
        const srcW = Math.max(1, this.sourceCanvas.width | 0);
        const srcH = Math.max(1, this.sourceCanvas.height | 0);
        const { width: cssW, height: cssH } = fitCanvasCss(srcW, srcH);
        this.sourceCanvas.style.width = `${cssW}px`;
        this.sourceCanvas.style.height = `${cssH}px`;
        this.sourceCanvas.style.maxWidth = '100vw';
        this.sourceCanvas.style.maxHeight = '100dvh';
        snapToDevicePixels(this.wrap);
        this.syncGpuBackingSize();
    }

    private syncGpuBackingSize(): void {
        const { width, height } = deviceBackingSize(this.sourceCanvas);
        this.upscaler.resize(width, height);
    }

    destroy(): void {
        unregisterCanvasPresenter(this.sourceCanvas);
        this.abort.abort();
        this.resizeObserver?.disconnect();
        this.resizeObserver = null;
        this.upscaler.destroy();
    }
}

/**
 * The CSS size to show a `srcW` x `srcH` canvas at in the window, keeping its aspect ratio. Decided in screen
 * pixels: a canvas that fits twice over or more stretches to fill the window, where the sharp filter blends at most
 * every other screen pixel; one that fits once but not twice shows one screen pixel per canvas pixel, centred,
 * since a smaller stretch blends nearly every pixel and looks soft; one larger than the window shrinks to fit.
 */
export function fitCanvasCss(srcW: number, srcH: number): { width: number; height: number } {
    const dpr = window.devicePixelRatio || 1;
    const fit = Math.min((Math.max(1, window.innerWidth) * dpr) / srcW, (Math.max(1, window.innerHeight) * dpr) / srcH);
    const scale = fit >= 2 || fit < 1 ? fit : 1;
    return {
        width: Math.max(1, Math.floor(srcW * scale)) / dpr,
        height: Math.max(1, Math.floor(srcH * scale)) / dpr,
    };
}

/**
 * Moves `element` (a `position: relative` box laid out by the page, e.g. centred) by under a screen pixel so its
 * corner is on one, and its canvases' measured bounds are whole screen pixels. It moves by layout offset
 * (`left`/`top`), not a transform: Chrome already paints a canvas at a half-pixel layout position on the nearest
 * whole pixel, and a transform's shift then moves that painted canvas off the pixel grid again, so the compositor
 * resamples it (blurred, and through the upscaler's `pixelated` canvas a row dropped and one repeated every few).
 */
export function snapToDevicePixels(element: HTMLElement): void {
    element.style.left = '';
    element.style.top = '';
    const dpr = window.devicePixelRatio || 1;
    const r = element.getBoundingClientRect();
    const dx = (Math.round(r.left * dpr) - r.left * dpr) / dpr;
    const dy = (Math.round(r.top * dpr) - r.top * dpr) / dpr;
    if (Math.abs(dx) > 1e-4) element.style.left = `${dx}px`;
    if (Math.abs(dy) > 1e-4) element.style.top = `${dy}px`;
}

/** The device-pixel size of an element as displayed. */
export function deviceBackingSize(element: Element): { width: number; height: number } {
    const rect = element.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    return {
        width: Math.max(1, Math.round(rect.width * dpr)),
        height: Math.max(1, Math.round(rect.height * dpr)),
    };
}

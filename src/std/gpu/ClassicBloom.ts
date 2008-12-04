// Copied by rs-lazarus from its std/src/gpu/ClassicBloom.ts into the RuneScape 2 (rev 524) client
// (built 2008-12-04), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import GpuDevice, { type BufferSlice } from './GpuDevice';
import SurfaceTargets from './SurfaceTargets';
import shader from '../wgsl/classicBloom.wgsl' with { type: 'text' };

interface BloomBindGroupEntry {
    readonly buffer: GPUBuffer;
    readonly source: GPUTexture;
    readonly glow: GPUTexture;
    readonly group: GPUBindGroup;
}

// The 647 BloomGLFilter runs a bright pass and two separable blur passes on 256-square targets.
export default class ClassicBloom {
    readonly capture: SurfaceTargets;
    private readonly module: GPUShaderModule;
    private readonly layout: GPUBindGroupLayout;
    private readonly pipelineLayout: GPUPipelineLayout;
    private readonly sampler: GPUSampler;
    private readonly pipelines = new Map<string, GPURenderPipeline>();
    private readonly scratch: GPUTexture[] = [];
    private readonly bindGroups: BloomBindGroupEntry[] = [];
    private readonly dynamicOffset = new Uint32Array(1);
    private readonly params = new Float32Array(8);
    private readonly bytes = new Uint8Array(this.params.buffer);
    private readonly views = new WeakMap<GPUTexture, GPUTextureView>();
    private uniformSlot: BufferSlice | undefined;
    private lastScene: GPUTexture | null = null;

    constructor(
        private readonly gpu: GpuDevice,
        samples: number
    ) {
        const device = gpu.device;
        this.capture = new SurfaceTargets(gpu, samples, 16, 'rgba16float');
        this.module = device.createShaderModule({ label: 'classic bloom', code: shader });
        this.sampler = device.createSampler({ minFilter: 'linear', magFilter: 'linear', addressModeV: 'mirror-repeat' });
        this.layout = device.createBindGroupLayout({
            entries: [
                { binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: 32 } },
                { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: {} },
                { binding: 2, visibility: GPUShaderStage.FRAGMENT, texture: {} },
                { binding: 3, visibility: GPUShaderStage.FRAGMENT, sampler: {} }
            ]
        });
        this.pipelineLayout = device.createPipelineLayout({ bindGroupLayouts: [this.layout] });
    }

    private view(texture: GPUTexture): GPUTextureView {
        let view = this.views.get(texture);
        if (!view) {
            view = texture.createView();
            this.views.set(texture, view);
        }
        return view;
    }

    private bindGroup(buffer: GPUBuffer, source: GPUTexture, glow: GPUTexture): GPUBindGroup {
        const groups = this.bindGroups;
        for (let i = 0; i < groups.length; i++) {
            const entry = groups[i];
            if (entry.buffer === buffer && entry.source === source && entry.glow === glow) {
                return entry.group;
            }
        }
        if (groups.length >= 32) {
            groups.length = 0;
        }
        const group = this.gpu.device.createBindGroup({
            layout: this.layout,
            entries: [
                { binding: 0, resource: { buffer, offset: 0, size: 32 } },
                { binding: 1, resource: this.view(source) },
                { binding: 2, resource: this.view(glow) },
                { binding: 3, resource: this.sampler }
            ]
        });
        groups.push({ buffer, source, glow, group });
        return group;
    }

    private texture(index: number, width: number, height: number): GPUTexture {
        const old = this.scratch[index];
        if (old?.width === width && old.height === height) {
            return old;
        }
        if (old) {
            this.gpu.retire(old);
            this.bindGroups.length = 0;
        }
        return (this.scratch[index] = this.gpu.device.createTexture({
            label: 'classic bloom intermediate',
            size: [width, height],
            format: 'rgba16float',
            usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING
        }));
    }

    private draw(entry: string, source: GPUTexture, glow: GPUTexture, dst: GPUTexture | SurfaceTargets, x = 0, y = 0): void {
        const window = dst instanceof SurfaceTargets;
        const key = entry + dst.format + dst.sampleCount;
        let pipe = this.pipelines.get(key);
        if (!pipe) {
            pipe = this.gpu.device.createRenderPipeline({
                label: 'classic bloom ' + entry,
                layout: this.pipelineLayout,
                vertex: { module: this.module, entryPoint: 'vs' },
                fragment: { module: this.module, entryPoint: entry, targets: [{ format: dst.format }] },
                primitive: { topology: 'triangle-list' },
                multisample: { count: dst.sampleCount }
            });
            this.pipelines.set(key, pipe);
        }
        this.params[0] = window ? source.width : dst.width;
        this.params[1] = window ? source.height : dst.height;
        this.params[6] = x;
        this.params[7] = y;
        const slot = this.gpu.uniform(this.bytes, this.uniformSlot);
        this.uniformSlot = slot;
        const group = this.bindGroup(slot.buffer, source, glow);
        const pass = this.gpu.getEncoder().beginRenderPass({
            label: 'classic bloom ' + entry,
            colorAttachments: [
                {
                    view: window ? dst.backView : this.view(dst),
                    loadOp: window ? 'load' : 'clear',
                    clearValue: [0, 0, 0, 0],
                    storeOp: 'store'
                }
            ]
        });
        pass.setPipeline(pipe);
        this.dynamicOffset[0] = slot.offset;
        pass.setBindGroup(0, group, this.dynamicOffset, 0, 1);
        if (window) {
            const left = Math.max(0, Math.min(dst.width, x));
            const top = Math.max(0, Math.min(dst.height, y));
            const right = Math.min(dst.width, x + source.width);
            const bottom = Math.min(dst.height, y + source.height);
            pass.setScissorRect(left, top, Math.max(0, right - left), Math.max(0, bottom - top));
        }
        pass.draw(3);
        pass.end();
    }

    resolve(window: SurfaceTargets, x: number, y: number, threshold: number, white: number, strength: number): void {
        const scene = this.capture.resolved();
        if (scene !== this.lastScene) {
            this.lastScene = scene;
            this.bindGroups.length = 0;
        }
        this.params[2] = threshold;
        this.params[3] = strength;
        this.params[4] = white;
        let width = 2 ** Math.floor(Math.log2(scene.width)),
            height = 2 ** Math.floor(Math.log2(scene.height));
        let index = 2,
            source = scene;
        while (width > 256 || height > 256) {
            const next = this.texture(index++, width, height);
            this.draw('downsample', source, source, next);
            source = next;
            if (width > 256) {
                width >>= 1;
            }
            if (height > 256) {
                height >>= 1;
            }
        }
        while (this.scratch.length > index) {
            const old = this.scratch.pop();
            if (old !== undefined) {
                this.gpu.retire(old);
                this.bindGroups.length = 0;
            }
        }
        const bright = this.texture(0, 256, 256),
            blur = this.texture(1, 256, 256);
        this.draw('bright', source, source, bright);
        this.draw('horizontal', bright, bright, blur);
        this.draw('vertical', blur, blur, bright);
        this.draw('composite', scene, bright, window, x, y);
    }

    dispose(): void {
        this.capture.dispose();
        for (const target of this.scratch) {
            this.gpu.retire(target);
        }
        this.scratch.length = 0;
        this.bindGroups.length = 0;
        this.uniformSlot = undefined;
        this.lastScene = null;
    }
}

// Copied by rs-lazarus from its std/src/gpu/TextureBindingCache.ts into the RuneScape 3 (rev 792)
// client (built 2014-01-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type GpuDevice from './GpuDevice';

interface TextureBindings {
    next?: WeakMap<GPUTexture | GPUSampler, TextureBindings>;
    group?: GPUBindGroup;
}

interface MruEntry {
    layout: GPUBindGroupLayout | null;
    count: number;
    r0: GPUTexture | GPUSampler | null;
    r1: GPUTexture | GPUSampler | null;
    r2: GPUTexture | GPUSampler | null;
    r3: GPUTexture | GPUSampler | null;
    r4: GPUTexture | GPUSampler | null;
    r5: GPUTexture | GPUSampler | null;
    group: GPUBindGroup | null;
}

function emptyMruEntry(): MruEntry {
    return { layout: null, count: -1, r0: null, r1: null, r2: null, r3: null, r4: null, r5: null, group: null };
}

/** Reuse immutable WebGPU bindings when OpenGL switches back to a previous set of textures and samplers. */
export default class TextureBindingCache {
    private readonly layouts = new WeakMap<GPUBindGroupLayout, TextureBindings>();
    private readonly views = new WeakMap<GPUTexture, GPUTextureView>();
    private readonly mru: MruEntry[] = [emptyMruEntry(), emptyMruEntry(), emptyMruEntry(), emptyMruEntry()];
    private mruGpu: GpuDevice | null = null;
    private mruEpoch = -1;
    private readonly onSubmit = (): void => {
        this.clearMru();
    };

    clearMru(): void {
        const mru = this.mru;
        for (let i = 0; i < 4; i++) {
            const e = mru[i];
            e.layout = null;
            e.count = -1;
            e.r0 = null;
            e.r1 = null;
            e.r2 = null;
            e.r3 = null;
            e.r4 = null;
            e.r5 = null;
            e.group = null;
        }
    }

    syncGpu(gpu: GpuDevice): void {
        if (this.mruGpu !== gpu) {
            if (this.mruGpu !== null && typeof this.mruGpu.removeSubmitListener === 'function') {
                this.mruGpu.removeSubmitListener(this.onSubmit);
            }
            this.clearMru();
            this.mruGpu = gpu;
            this.mruEpoch = gpu.epoch;
            if (typeof gpu.addSubmitListener === 'function') {
                gpu.addSubmitListener(this.onSubmit);
            }
        } else if (this.mruEpoch !== gpu.epoch) {
            this.clearMru();
            this.mruEpoch = gpu.epoch;
        }
    }

    dispose(): void {
        if (this.mruGpu !== null && typeof this.mruGpu.removeSubmitListener === 'function') {
            this.mruGpu.removeSubmitListener(this.onSubmit);
        }
        this.mruGpu = null;
        this.mruEpoch = -1;
        this.clearMru();
    }

    get(device: GPUDevice, layout: GPUBindGroupLayout, stages: readonly { unit: number; dimension?: GPUTextureViewDimension }[], resources: readonly (GPUTexture | GPUSampler)[]): GPUBindGroup {
        const n = stages.length * 2;
        let r0: GPUTexture | GPUSampler | null = null;
        let r1: GPUTexture | GPUSampler | null = null;
        let r2: GPUTexture | GPUSampler | null = null;
        let r3: GPUTexture | GPUSampler | null = null;
        let r4: GPUTexture | GPUSampler | null = null;
        let r5: GPUTexture | GPUSampler | null = null;
        if (n <= 6) {
            if (n >= 2) {
                r0 = resources[0];
                r1 = resources[1];
            }
            if (n >= 4) {
                r2 = resources[2];
                r3 = resources[3];
            }
            if (n === 6) {
                r4 = resources[4];
                r5 = resources[5];
            }
            const mru = this.mru;
            for (let i = 0; i < 4; i++) {
                const e = mru[i];
                if (e.group !== null && e.layout === layout && e.count === n && (n === 0 || (e.r0 === r0 && e.r1 === r1 && (n <= 2 || (e.r2 === r2 && e.r3 === r3 && (n <= 4 || (e.r4 === r4 && e.r5 === r5))))))) {
                    if (i !== 0) {
                        for (let j = i; j > 0; j--) {
                            mru[j] = mru[j - 1];
                        }
                        mru[0] = e;
                    }
                    return e.group;
                }
            }
        }
        let bindings = this.layouts.get(layout);
        if (bindings === undefined) {
            bindings = {};
            this.layouts.set(layout, bindings);
        }
        for (let i = 0; i < n; i++) {
            const resource = resources[i];
            const children: WeakMap<GPUTexture | GPUSampler, TextureBindings> = (bindings.next ??= new WeakMap());
            let child = children.get(resource);
            if (child === undefined) {
                child = {};
                children.set(resource, child);
            }
            bindings = child;
        }
        let group = bindings.group;
        if (group === undefined) {
            const entries: GPUBindGroupEntry[] = [];
            for (let i = 0; i < stages.length; i++) {
                const texture = resources[2 * i] as GPUTexture;
                let view = this.views.get(texture);
                if (!view) {
                    view = texture.createView({ dimension: stages[i].dimension ?? '2d' });
                    this.views.set(texture, view);
                }
                const binding = 2 * stages[i].unit;
                entries.push({ binding, resource: view }, { binding: binding + 1, resource: resources[2 * i + 1] as GPUSampler });
            }
            group = device.createBindGroup({ layout, entries });
            bindings.group = group;
        }
        if (n <= 6) {
            const mru = this.mru;
            const slot = mru[3];
            mru[3] = mru[2];
            mru[2] = mru[1];
            mru[1] = mru[0];
            mru[0] = slot;
            slot.layout = layout;
            slot.count = n;
            slot.r0 = r0;
            slot.r1 = r1;
            slot.r2 = r2;
            slot.r3 = r3;
            slot.r4 = r4;
            slot.r5 = r5;
            slot.group = group;
        }
        return group;
    }
}

// Copied by rs-lazarus from its std/src/gpu/SpriteCapture.ts into the RuneScape 2 (rev 672) client
// (built 2011-10-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type GpuDevice from './GpuDevice';
import source from '../wgsl/spriteCapture.wgsl' with { type: 'text' };

const pipelines = new WeakMap<GPUDevice, Map<number, GPURenderPipeline>>();

// The Java sprite copies framebuffer rows and writes them to its texture. Both images are GPU-resident here.
export function captureSprite(gpu: GpuDevice, screen: GPUTexture, destination: GPUTexture, sx: number, sy: number, x: number, y: number, width: number, height: number, mode: number, opaque: boolean, flipDestination: boolean): void {
    if (width <= 0 || height <= 0 || (mode > 3 && !flipDestination)) return;
    const left = Math.max(0, x),
        top = Math.max(0, y);
    const right = Math.min(x + width, destination.width),
        bottom = Math.min(y + height, destination.height);
    if (right <= left || bottom <= top) return;
    const mask = mode < 0 || flipDestination ? GPUColorWrite.ALL : GPUColorWrite.ALPHA;
    let cache = pipelines.get(gpu.device);
    if (!cache) pipelines.set(gpu.device, (cache = new Map()));
    const key = mask;
    let pipeline = cache.get(key);
    if (!pipeline) {
        const module = gpu.device.createShaderModule({ code: source });
        pipeline = gpu.device.createRenderPipeline({
            layout: 'auto',
            vertex: { module, entryPoint: 'vs' },
            fragment: { module, entryPoint: 'fs', targets: [{ format: 'rgba8unorm', writeMask: mask }] }
        });
        cache.set(key, pipeline);
    }
    const flags = (opaque ? 1 : 0) | (flipDestination ? 2 : 0);
    const params = Int32Array.of(sx - x, mode <= -2 ? sy + height - 1 + y : sy - y, mode, flags);
    const slot = gpu.uniform(new Uint8Array(params.buffer));
    const entries: GPUBindGroupEntry[] = [
        { binding: 0, resource: screen.createView() },
        { binding: 1, resource: { buffer: slot.buffer, offset: slot.offset, size: 16 } }
    ];
    gpu.endPass();
    if (flipDestination) {
        const size = { width: destination.width, height: destination.height };
        const previous = gpu.device.createTexture({ size, format: destination.format, usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING });
        gpu.getEncoder().copyTextureToTexture({ texture: destination }, { texture: previous }, size);
        entries.push({ binding: 2, resource: previous.createView() });
        gpu.retire(previous);
    } else entries.push({ binding: 2, resource: screen.createView() });
    const group = gpu.device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries });
    const pass = gpu.getEncoder().beginRenderPass({ colorAttachments: [{ view: destination.createView({ mipLevelCount: 1 }), loadOp: 'load', storeOp: 'store' }] });
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, group);
    pass.setScissorRect(left, top, right - left, bottom - top);
    pass.draw(3);
    pass.end();
}

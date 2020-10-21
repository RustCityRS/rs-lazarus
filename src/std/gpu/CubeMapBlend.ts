// Copied by rs-lazarus from its std/src/gpu/CubeMapBlend.ts into the RuneScape 3 (rev 916) client
// (built 2020-10-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type GpuDevice from './GpuDevice';
import source from '../wgsl/cubeMapBlend.wgsl' with { type: 'text' };

const programs = new WeakMap<GPUDevice, { pipeline: GPURenderPipeline; sampler: GPUSampler }>();
const views = new WeakMap<GPUTexture, GPUTextureView[]>();

function faceView(texture: GPUTexture, face: number, mip: number): GPUTextureView {
    let list = views.get(texture);
    if (!list) views.set(texture, (list = []));
    return (list[mip * 6 + face] ??= texture.createView({ dimension: '2d', baseArrayLayer: face, arrayLayerCount: 1, baseMipLevel: mip, mipLevelCount: 1 }));
}

export function blendCubeMaps(gpu: GpuDevice, first: GPUTexture, second: GPUTexture, factor: number, output: GPUTexture): void {
    const device = gpu.device;
    let program = programs.get(device);
    if (!program) {
        const module = device.createShaderModule({ label: '647 cube map interpolation', code: source });
        const pipeline = device.createRenderPipeline({ layout: 'auto', vertex: { module, entryPoint: 'vertex' }, fragment: { module, entryPoint: 'fragment', targets: [{ format: 'rgba8unorm' }] } });
        program = { pipeline, sampler: device.createSampler({ minFilter: 'linear', magFilter: 'linear', addressModeU: 'clamp-to-edge', addressModeV: 'clamp-to-edge' }) };
        programs.set(device, program);
    }
    const { pipeline, sampler } = program;
    const data = Float32Array.of(Math.max(0, Math.min(1, factor)));
    const slot = gpu.uniform(new Uint8Array(data.buffer));
    const uniform = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer: slot.buffer, offset: slot.offset, size: 4 } }] });
    gpu.endPass();
    const encoder = gpu.getEncoder();
    for (let level = 0; level < output.mipLevelCount; level++) {
        for (let face = 0; face < 6; face++) {
            const a = level === 0 ? faceView(first, face, 0) : faceView(output, face, level - 1);
            const b = level === 0 ? faceView(second, face, 0) : a;
            const textures = device.createBindGroup({
                layout: pipeline.getBindGroupLayout(1),
                entries: [
                    { binding: 0, resource: a },
                    { binding: 1, resource: b },
                    { binding: 2, resource: sampler }
                ]
            });
            const pass = encoder.beginRenderPass({ colorAttachments: [{ view: faceView(output, face, level), loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 0] }] });
            pass.setPipeline(pipeline);
            pass.setBindGroup(0, uniform);
            pass.setBindGroup(1, textures);
            pass.draw(3);
            pass.end();
        }
    }
}

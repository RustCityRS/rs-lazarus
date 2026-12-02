import type GpuDevice from './GpuDevice';

const programs = new WeakMap<GPUDevice, { pipeline: GPURenderPipeline; sampler: GPUSampler }>();
const views = new WeakMap<GPUTexture, GPUTextureView[]>();
const source = `
@group(0) @binding(0) var<uniform> factor: f32;
@group(1) @binding(0) var first: texture_2d<f32>;
@group(1) @binding(1) var second: texture_2d<f32>;
@group(1) @binding(2) var linearSampler: sampler;
struct Vertex { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv);
}
@fragment fn fragment(v: Vertex) -> @location(0) vec4f {
    return mix(textureSample(first, linearSampler, v.uv), textureSample(second, linearSampler, v.uv), factor);
}`;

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

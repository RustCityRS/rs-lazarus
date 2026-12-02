import type GpuDevice from './GpuDevice';

const pipelines = new WeakMap<GPUDevice, Map<number, GPURenderPipeline>>();
const source = `
struct Params { offset: vec2<i32>, mode: i32, flags: i32 }
@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var previous: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    var sourcePoint = vec2<i32>(pos.xy) + params.offset;
    if (params.mode <= -2) { sourcePoint.y = params.offset.y - i32(pos.y); }
    let value = textureLoad(screen, sourcePoint, 0);
    if (params.mode == -3) { return vec4<f32>(value.rgb * 0.5 + 0.499, 1.0); }
    let point = vec2<i32>(pos.xy);
    var rgb = vec3<f32>(0.0);
    var alpha = 1.0;
    if ((params.flags & 2) != 0) {
        let old = textureLoad(previous, vec2<i32>(point.x, i32(textureDimensions(previous).y) - 1 - point.y), 0);
        rgb = old.rgb;
        alpha = old.a;
    }
    if (params.mode < 0) { return vec4<f32>(value.rgb, 1.0); }
    switch (params.mode) {
        case 0: { alpha = value.r; }
        case 1: { alpha = value.g; }
        case 2: { alpha = value.b; }
        case 3: { alpha = select(0.0, 1.0, (params.flags & 1) != 0 || any(value != vec4<f32>(0.0))); }
        default: {}
    }
    return vec4<f32>(rgb, alpha);
}`;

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

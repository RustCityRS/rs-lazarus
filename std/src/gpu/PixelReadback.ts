import { copyWindowToTexture, type CopySource, type PixelTransfer } from './FramebufferCopy';
import type GpuDevice from './GpuDevice';

// glReadPixels. Host code, not a Java port.
//
// GL reads the window synchronously; WebGPU reads textures back only asynchronously (mapAsync). The one synchronous
// GPU readback a page has is a 2D canvas drawing a WebGPU canvas: drawImage waits for the GPU. So the region is
// drawn (one pixel per GL pixel, GL rows bottom-up) into a small WebGPU canvas and read through a 2D canvas. It stalls
// the frame, much as glReadPixels does on a real driver; the client reads rarely (sprite captures, screenshots).

interface Readback {
    readonly device: GPUDevice;
    readonly canvas: HTMLCanvasElement | OffscreenCanvas;
    readonly context: GPUCanvasContext;
    readonly reader: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;
    readonly readerCanvas: HTMLCanvasElement | OffscreenCanvas;
}

let readback: Readback | null = null;

function canvas(width: number, height: number): HTMLCanvasElement | OffscreenCanvas {
    if (typeof document !== 'undefined') {
        const c = document.createElement('canvas');
        c.width = width;
        c.height = height;
        return c;
    }
    return new OffscreenCanvas(width, height);
}

function readbackFor(gpu: GpuDevice, width: number, height: number): Readback {
    if (readback === null || readback.device !== gpu.device) {
        const target = canvas(width, height);
        const context = target.getContext('webgpu') as GPUCanvasContext | null;
        const readerCanvas = canvas(width, height);
        const reader = readerCanvas.getContext('2d', { willReadFrequently: true }) as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
        if (context === null || reader === null) throw new Error('WebGpuGL: no canvas for glReadPixels');
        context.configure({ device: gpu.device, format: 'rgba8unorm', alphaMode: 'opaque', usage: GPUTextureUsage.RENDER_ATTACHMENT });
        readback = { device: gpu.device, canvas: target, context, reader, readerCanvas };
    }
    if (readback.canvas.width !== width || readback.canvas.height !== height) {
        readback.canvas.width = width;
        readback.canvas.height = height;
    }
    if (readback.readerCanvas.width < width || readback.readerCanvas.height < height) {
        readback.readerCanvas.width = Math.max(width, readback.readerCanvas.width);
        readback.readerCanvas.height = Math.max(height, readback.readerCanvas.height);
    }
    return readback;
}

/** Primes the worker's CPU canvas while the page can service Chromium's first 2D raster allocation.
 * A later synchronous jagdx Download can then draw and read pixels while the page waits for it. */
export function prepareWorkerReadback(gpu: GpuDevice): void {
    const { reader } = readbackFor(gpu, 1, 1);
    reader.fillRect(0, 0, 1, 1);
    reader.getImageData(0, 0, 1, 1);
}

const bytePipelines = new WeakMap<GPUDevice, GPURenderPipeline>();

// OpenGL glGetTexImage is synchronous. Encode three raw storage bytes per opaque canvas pixel
// so compositing cannot premultiply away transparent RGB or alter floating-point bit patterns.
function bytePipeline(device: GPUDevice): GPURenderPipeline {
    let pipeline = bytePipelines.get(device);
    if (pipeline) return pipeline;
    const module = device.createShaderModule({ label: 'gl-get-tex-image', code: `
        @group(0) @binding(0) var<storage, read> words: array<u32>;
        fn byteAt(i: u32) -> f32 { return f32((words[i / 4u] >> ((i % 4u) * 8u)) & 255u) / 255.0; }
        @vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            return vec4f(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0, 0, 1);
        }
        @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
            let i = (u32(p.y) * 256u + u32(p.x)) * 3u;
            return vec4f(byteAt(i), byteAt(i + 1u), byteAt(i + 2u), 1);
        }` });
    pipeline = device.createRenderPipeline({ layout: 'auto', vertex: { module, entryPoint: 'vertex' },
        fragment: { module, entryPoint: 'fragment', targets: [{ format: 'rgba8unorm' }] } });
    bytePipelines.set(device, pipeline);
    return pipeline;
}

// OpenGL 2.1 glGetTexImage, resident mip level/face or 3D slices in GL row order.
export function readTextureBytes(gpu: GpuDevice, texture: GPUTexture, level: number, layer: number,
    width: number, height: number, depth: number, texelBytes: number): Uint8Array<ArrayBuffer> {
    const physicalW = Math.max(1, texture.width >> level), physicalH = Math.max(1, texture.height >> level);
    const stride = Math.ceil(physicalW * texelBytes / 256) * 256;
    const rowsPerCopy = Math.min(physicalH, Math.max(1, Math.floor(512 * 1024 / stride)));
    const device = gpu.device, pipeline = bytePipeline(device);
    const buffer = device.createBuffer({ size: stride * rowsPerCopy, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.STORAGE });
    const group = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer } }] });
    const out = new Uint8Array(width * height * depth * texelBytes);
    gpu.endPass();
    try {
        for (let z = 0; z < depth; z++) {
            let row = 0;
            for (let y = 0; y < physicalH; y += rowsPerCopy) {
                const rows = Math.min(physicalH - y, rowsPerCopy);
                const encodedHeight = Math.ceil(stride * rows / (256 * 3));
                const r = readbackFor(gpu, 256, encodedHeight);
                const encoder = gpu.getEncoder();
                encoder.copyTextureToBuffer({ texture, mipLevel: level, origin: [0, y, layer + z] },
                    { buffer, bytesPerRow: stride }, [physicalW, rows, 1]);
                const pass = encoder.beginRenderPass({ colorAttachments: [{ view: r.context.getCurrentTexture().createView(),
                    loadOp: 'clear', clearValue: [0, 0, 0, 1], storeOp: 'store' }] });
                pass.setPipeline(pipeline);
                pass.setBindGroup(0, group);
                pass.draw(3);
                pass.end();
                gpu.submit();
                r.reader.drawImage(r.canvas, 0, 0);
                const rgb = r.reader.getImageData(0, 0, 256, encodedHeight).data;
                for (; row < height; row++) {
                    const py = Math.floor((row + 0.5) * physicalH / height);
                    if (py >= y + rows) break;
                    for (let x = 0; x < width; x++) {
                        const src = (py - y) * stride + Math.floor((x + 0.5) * physicalW / width) * texelBytes;
                        const dst = ((z * height + row) * width + x) * texelBytes;
                        for (let k = 0; k < texelBytes; k++) out[dst + k] = rgb[src + k + Math.floor((src + k) / 3)];
                    }
                }
            }
        }
    } finally {
        buffer.destroy();
    }
    return out;
}

/**
 * The RGBA bytes of the window rectangle (x, y, width, height) in GL coordinates, one pixel per GL pixel, the window's
 * GL row y first (as glReadPixels packs them). Submits the work encoded so far. Alpha reads as 255.
 */
export function readWindowPixels(
    gpu: GpuDevice,
    window: GPUTexture,
    windowWidth: number,
    windowHeight: number,
    x: number,
    y: number,
    width: number,
    height: number,
    transfer: PixelTransfer,
    source?: CopySource
): Uint8ClampedArray {
    const r = readbackFor(gpu, width, height);
    copyWindowToTexture(gpu, window, windowWidth, windowHeight, r.context.getCurrentTexture(), 0, 0, 0, 0, x, y, width, height, transfer, source);
    gpu.submit();
    r.reader.clearRect(0, 0, width, height);
    r.reader.drawImage(r.canvas, 0, 0);
    return r.reader.getImageData(0, 0, width, height).data;
}

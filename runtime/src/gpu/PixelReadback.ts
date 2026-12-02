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

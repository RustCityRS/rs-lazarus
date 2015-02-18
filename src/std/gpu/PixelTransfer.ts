// Copied by rs-lazarus from its std/src/gpu/PixelTransfer.ts into the RuneScape 3 (rev 837) client
// (built 2015-02-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GlUnsupported } from './GlEnums';
import { type default as GlState, ServerFlag } from './GlState';
import GpuDevice, { COLOR_FORMAT, DEPTH_FORMAT } from './GpuDevice';
import SurfaceTargets, { type Rect, glLogicalBoxToRect } from './SurfaceTargets';
import pixelTransferWgsl from '../wgsl/pixelTransfer.wgsl' with { type: 'text' };

// glDrawPixels and glCopyPixels both disable alpha, blend and depth testing. The GL window-space
// raster position and zoom select a rectangle of fragments. GL client-data row zero is the bottom source row;
// framebuffer row zero is stored at the opposite edge in the WebGPU texture.
const pipelines = new WeakMap<GpuDevice, Map<number, GPURenderPipeline>>();
const UNSUPPORTED_FRAGMENT_TESTS = ServerFlag.Blend | ServerFlag.Depth | ServerFlag.Alpha | ServerFlag.Fog;
const transferParamsF32 = new Float32Array(12);
const transferParamsI32 = new Int32Array(transferParamsF32.buffer, 16, 8);
const transferParamsBytes = new Uint8Array(transferParamsF32.buffer);
const transferRect: Rect = { x: 0, y: 0, width: 0, height: 0 };

function pipeline(gpu: GpuDevice, samples: number, format: GPUTextureFormat, hasDepth: boolean, alphaToCoverage: boolean, preserveAlpha: boolean): GPURenderPipeline {
    let cache = pipelines.get(gpu);
    if (cache === undefined) {
        cache = new Map();
        pipelines.set(gpu, cache);
    }
    const key = samples + (format === COLOR_FORMAT ? 0 : 8) + (hasDepth ? 0 : 16) + (alphaToCoverage ? 32 : 0) + (preserveAlpha ? 64 : 0);
    let result = cache.get(key);
    if (result === undefined) {
        const shader = gpu.device.createShaderModule({ label: 'gl-pixel-transfer', code: pixelTransferWgsl });
        result = gpu.device.createRenderPipeline({
            label: 'gl-pixel-transfer-' + samples,
            layout: 'auto',
            vertex: { module: shader, entryPoint: 'vs' },
            fragment: { module: shader, entryPoint: 'fs', targets: [{ format, writeMask: preserveAlpha ? 7 : 15 }] },
            primitive: { topology: 'triangle-list' },
            depthStencil: hasDepth ? { format: DEPTH_FORMAT, depthWriteEnabled: false, depthCompare: 'always' } : undefined,
            multisample: { count: samples, alphaToCoverageEnabled: alphaToCoverage }
        });
        cache.set(key, result);
    }
    return result;
}

export function transferPixels(state: GlState, targets: SurfaceTargets, source: GPUTexture, x: number, y: number, width: number, height: number, fromFramebuffer: boolean, opaque: boolean): void {
    const enabledMask = state.enabled.mask;
    const tests = targets.hasDepth ? UNSUPPORTED_FRAGMENT_TESTS : UNSUPPORTED_FRAGMENT_TESTS & ~ServerFlag.Depth;
    if ((enabledMask & tests) !== 0) throw new GlUnsupported('fragment tests on a pixel transfer are not supported');
    // A supersampled window (rs-lazarus): GL coordinates are logical, the buffers physical.
    const sx = targets.scaleX;
    const sy = targets.scaleY;
    let rect: Rect;
    if ((enabledMask & ServerFlag.Scissor) !== 0) {
        const sc = state.scissor;
        const clipped = glLogicalBoxToRect(sc[0], sc[1], sc[2], sc[3], sx, sy, targets.width, targets.height, transferRect, targets.bottomUp);
        if (clipped === null) return;
        rect = clipped;
    } else {
        transferRect.x = 0;
        transferRect.y = 0;
        transferRect.width = targets.width;
        transferRect.height = targets.height;
        rect = transferRect;
    }
    let srcX = x;
    let srcY = y;
    let srcW = width;
    let srcH = height;
    let zoomX = state.pixelZoomX;
    let zoomY = state.pixelZoomY;
    if (fromFramebuffer) {
        // The source rectangle is in the (physical) back buffer; the copy keeps its scale.
        if (sx !== 1 || sy !== 1) {
            const px0 = Math.round(x * sx);
            const py0 = Math.round(y * sy);
            const px1 = Math.round((x + width) * sx);
            const py1 = Math.round((y + height) * sy);
            srcX = px0;
            srcY = py0;
            srcW = px1 - px0;
            srcH = py1 - py0;
            if (srcW <= 0 || srcH <= 0) return;
        }
    } else {
        // Client pixels are logical: each covers scale physical pixels.
        zoomX *= sx;
        zoomY *= sy;
    }
    transferParamsF32[0] = state.rasterPos[0] * sx;
    transferParamsF32[1] = state.rasterPos[1] * sy;
    transferParamsF32[2] = zoomX;
    transferParamsF32[3] = zoomY;
    transferParamsI32[0] = srcX;
    transferParamsI32[1] = srcY;
    transferParamsI32[2] = srcW;
    transferParamsI32[3] = srcH;
    transferParamsI32[4] = targets.height;
    transferParamsI32[5] = source.height;
    transferParamsI32[6] = fromFramebuffer ? 1 : 0;
    const alphaToCoverage = state.alphaToCoverageEnabled(targets.sampleCount);
    // Client pixel data supplies coverage even when the destination has no alpha channel.
    const preserveAlpha = alphaToCoverage && opaque && !fromFramebuffer;
    transferParamsI32[7] = opaque && !preserveAlpha ? 1 : 0;
    const gpu = targets.gpu;
    const slot = gpu.uniform(transferParamsBytes);
    const pipe = pipeline(gpu, targets.sampleCount, targets.format, targets.hasDepth, alphaToCoverage, preserveAlpha);
    const group = gpu.device.createBindGroup({
        layout: pipe.getBindGroupLayout(0),
        entries: [
            { binding: 0, resource: source.createView() },
            { binding: 1, resource: { buffer: slot.buffer, offset: slot.offset, size: transferParamsBytes.byteLength } }
        ]
    });
    const pass = targets.currentPass();
    if (targets.passEpoch !== undefined) targets.passEpoch++;
    pass.setPipeline(pipe);
    pass.setBindGroup(0, group);
    pass.setViewport(0, 0, targets.width, targets.height, 0, 1);
    pass.setScissorRect(rect.x, rect.y, rect.width, rect.height);
    pass.draw(3);
}

// Copied by rs-lazarus from its std/src/gpu/index.ts into the RuneScape 3 (rev 796) client (built
// 2014-02-11), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

/// <reference types="@webgpu/types" />
/// <reference path="../wgsl/wgsl.d.ts" />
import { Canvas } from '../java/awt/Canvas';
import { GLCapabilities } from './GlTypes';
import BrowserGlCanvas from './BrowserGlCanvas';
import WorkerGlCanvas from './WorkerGlCanvas';
import { workerGlSurface } from '../web/worker-display';
import GpuDevice from './GpuDevice';
import { defaultSurface, releasePresenter, type WebGpuSurface } from './Presenter';
import { registerWebGpuDrawableFactory, WebGpuContext, WebGpuDrawable, WebGpuDrawableFactory, webGpuCapsProfile } from './WebGpuDrawableFactory';
import type WebGpuGL from './WebGpuGL';
import { prepareGlRenderer, workerGlDrawable } from './gl/render-client';

export { BrowserGlCanvas, GpuDevice, registerWebGpuDrawableFactory, webGpuCapsProfile, WebGpuContext, WebGpuDrawable, WebGpuDrawableFactory };
export type { default as GraphicsDriver } from './GraphicsDriver';
export type { WebGpuGL };

const canvasOverlays = new WeakMap<HTMLCanvasElement, BrowserGlCanvas>();
let workerOverlay: WorkerGlCanvas | null = null;

// The WebGPU overlay above a java.awt.Canvas's host element, created on first use. For a client in
// a worker it is the surface the page laid over the canvas (`web/page-host.ts`).
function overlayFor(target: object): BrowserGlCanvas | WorkerGlCanvas | null {
    if (!(target instanceof Canvas)) return null;
    const hostCanvas = target.$getHostCanvas();
    if (hostCanvas === null) return null;
    const worker = workerGlSurface();
    if (worker !== null) {
        if (workerOverlay === null) workerOverlay = new WorkerGlCanvas(worker.surface, hostCanvas, worker.link);
        else workerOverlay.setInput(hostCanvas);
        return workerOverlay;
    }
    let glCanvas = canvasOverlays.get(hostCanvas);
    if (!glCanvas) {
        glCanvas = new BrowserGlCanvas(hostCanvas);
        canvasOverlays.set(hostCanvas, glCanvas);
        target.$glCanvas = hostCanvas;
    }
    return glCanvas;
}

/** Creates a fresh DOM overlay when the WebGPU drawable transfers to a dedicated render worker. */
export function renderWorkerOverlay(target: object): BrowserGlCanvas | null {
    const input = target instanceof Canvas ? target.$getHostCanvas() : null;
    if (!input || typeof input.transferControlToOffscreen !== 'function') return null;
    releasePresenter(target);
    canvasOverlays.get(input)?.dispose();
    canvasOverlays.delete(input);
    return new BrowserGlCanvas(input);
}

// A canvas surface. Supersampled: the buffers have the overlay's display-pixel size and GL sees the canvas size as
// its logical window. Otherwise the buffers have the canvas size and presenting scales them to the display.
export function canvasSurface(target: object, supersample: boolean): WebGpuSurface | null {
    const glCanvas = target instanceof WorkerGlCanvas ? target : overlayFor(target);
    if (glCanvas === null) return defaultSurface(target);
    const base = defaultSurface(glCanvas);
    if (base === null) return null;
    const sizeTargets: WebGpuSurface['sizeTargets'] = glCanvas instanceof BrowserGlCanvas
        ? targets => glCanvas.sizeTargets(targets, supersample)
        : undefined;
    const onRealized = (realized: boolean): void => {
        glCanvas.setVisible(realized);
    };
    if (!supersample) {
        return {
            width: () => glCanvas.getWidth(),
            height: () => glCanvas.getHeight(),
            sizeTargets,
            canvasContext: base.canvasContext,
            onRealized,
        };
    }
    return {
        width: () => glCanvas.getBackingWidth(),
        height: () => glCanvas.getBackingHeight(),
        sizeTargets,
        logicalWidth: () => glCanvas.getWidth(),
        logicalHeight: () => glCanvas.getHeight(),
        canvasContext: base.canvasContext,
        onRealized,
    };
}

let acquiring: Promise<GpuDevice | null> | null = null;

/**
 * The page's WebGPU device, acquired once (adapter and device requests are async, GL calls are not, so a host
 * awaits this before the client starts). Resolves null when WebGPU or an adapter is unavailable.
 */
export function ensureWebGpuDevice(): Promise<GpuDevice | null> {
    const current = GpuDevice.current();
    if (current !== null && !current.lost) return Promise.resolve(current);
    acquiring ??= GpuDevice.acquire()
        .catch(() => null)
        .finally(() => {
            acquiring = null;
        });
    return acquiring;
}

/**
 * Acquires the page's WebGPU device and registers the JOGL `WebGpuDrawableFactory`.
 * Called automatically at boot ONLY by revisions that reference JOGL (`javax/media/opengl/*`).
 */
export async function initJoglWebGpu(): Promise<boolean> {
    const [device] = await Promise.all([ensureWebGpuDevice(), prepareGlRenderer()]);
    if (device === null) {
        return false;
    }
    return registerWebGpuDrawableFactory(webGpuCapsProfile(device.device.limits), {
        device,
        resolveSurface: target => canvasSurface(target, true),
        workerDrawable: (target, caps) => workerGlDrawable(target, caps, renderWorkerOverlay),
    });
}

/** A GL context on a canvas, for native GL bindings (jaggl, jagdx) that create their own contexts. */
export interface CanvasGlContext {
    readonly drawable: WebGpuDrawable;
    readonly context: WebGpuContext;
    /** The driver: the GL entry points plus the GraphicsDriver extensions. */
    readonly gl: WebGpuGL;
}

export interface CanvasGlOptions {
    /** Multisampling as GL asks for it: 2 or more gives 4x MSAA (WebGPU's only multisample count). */
    readonly samples?: number;
    readonly alphaBits?: number;
    /**
     * Render at display resolution with a logical-resolution UI layer. Off by default: glReadPixels,
     * glCopyTexSubImage, glCopyPixels from the window, bloom capture and sprite capture read 1:1 windows.
     */
    readonly supersample?: boolean;
}

const nativeFactories = new WeakMap<GpuDevice, [WebGpuDrawableFactory, WebGpuDrawableFactory]>();

/**
 * A realized drawable and a new context on `canvas` (a java.awt.Canvas), drawing through the page's WebGPU device.
 * Needs ensureWebGpuDevice() to have resolved; returns null without a device or for a target that is not a canvas.
 *
 * The caller then follows the GLContext/GLDrawable contracts: `context.makeCurrent()` before drawing (it returns
 * CONTEXT_NOT_CURRENT while the canvas has no size), `drawable.swapBuffers()` to present,
 * `context.release()` to unbind, and `context.destroy()` plus `drawable.setRealized(false)` to free it. The GL
 * window follows the canvas size; it is read on every draw.
 */
export function createCanvasGlContext(canvas: object, options: CanvasGlOptions = {}): CanvasGlContext | null {
    const device = GpuDevice.current();
    if (device === null || device.lost) return null;
    let factories = nativeFactories.get(device);
    if (factories === undefined) {
        const profile = webGpuCapsProfile(device.device.limits);
        factories = [
            new WebGpuDrawableFactory(profile, { device, resolveSurface: target => canvasSurface(target, false) }),
            new WebGpuDrawableFactory(profile, { device, resolveSurface: target => canvasSurface(target, true) }),
        ];
        nativeFactories.set(device, factories);
    }
    const factory = factories[options.supersample ? 1 : 0];
    const caps = new GLCapabilities();
    if ((options.samples ?? 0) >= 2) {
        caps.setSampleBuffers(true);
        caps.setNumSamples(options.samples!);
    }
    if (options.alphaBits !== undefined) caps.setAlphaBits(options.alphaBits);
    let drawable: WebGpuDrawable;
    try {
        drawable = factory.getGLDrawable(canvas, caps, null) as WebGpuDrawable;
    } catch {
        return null;
    }
    drawable.setRealized(true);
    const context = drawable.createContext(null) as WebGpuContext;
    return { drawable, context, gl: context.driver() };
}

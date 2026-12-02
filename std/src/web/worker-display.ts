// What a client in a worker shows on the page beyond its own 2D canvas (which the browser
// composites by itself): the 2D canvas upscaled on the GPU into the surface the page laid over it,
// and the WebGPU surface GL renders into (`gpu/index.ts` takes it from here).

import { registerCanvasPresenter } from './awt-host';
import type { PageInit, PageLink } from './page-link';
import { SharpUpscaler } from './scaler';

let glSurface: OffscreenCanvas | null = null;
let glLink: PageLink | null = null;

/** The WebGPU surface over the client's canvas and the page's link, when the client runs in a worker. */
export function workerGlSurface(): { surface: OffscreenCanvas; link: PageLink } | null {
    return glSurface !== null && glLink !== null ? { surface: glSurface, link: glLink } : null;
}

export function startWorkerDisplay(init: PageInit, link: PageLink, upscale: boolean): void {
    glSurface = init.glSurface;
    glLink = link;
    if (!upscale) return;

    const source = init.canvas;
    const target = init.scalerSurface;
    // The upscaler can copy the canvas before the client attaches to it, and copyExternalImageToTexture
    // rejects a canvas with no context yet. The client's getContext('2d') (no options) gets this same one.
    source.getContext('2d');
    const nextFrame: (cb: () => void) => void =
        typeof (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame === 'function'
            ? (cb) => (globalThis as unknown as { requestAnimationFrame(cb: () => void): number }).requestAnimationFrame(cb)
            : (cb) => setTimeout(cb, 16);
    let scheduled = false;
    const upscaler = new SharpUpscaler(target, (gpu) => {
        link.post({ t: 'scaler', gpu });
        if (gpu) schedule();
    });
    const schedule = (): void => {
        if (scheduled || !upscaler.ready) return;
        scheduled = true;
        nextFrame(() => {
            scheduled = false;
            const w = Math.max(1, link.state.scalerBackingWidth | 0);
            const h = Math.max(1, link.state.scalerBackingHeight | 0);
            if (target.width !== w) target.width = w;
            if (target.height !== h) target.height = h;
            upscaler.render(source);
        });
    };
    registerCanvasPresenter(source as unknown as HTMLCanvasElement, schedule);
    link.on('state', schedule);
    void upscaler.init();
}

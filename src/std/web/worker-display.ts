// Copied by rs-lazarus from its std/src/web/worker-display.ts into the Old School RuneScape (rev
// 174) client (built 2018-08-23), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// What a client in a worker shows on the page beyond its own 2D canvas (which the browser
// composites by itself): the 2D canvas upscaled on the GPU into the surface the page laid over it,
// and the WebGPU surface GL renders into (`gpu/index.ts` takes it from here).

import { type PageInit, type PageLink, PageMessage } from './page-link';
import { registerCanvasPresenter } from './awt-host';
import { ScaledCanvasPresenter } from './scaler';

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
    const upscaler = new ScaledCanvasPresenter(source, target, (gpu) => {
        link.post({ t: PageMessage.Scaler, gpu });
    });
    const resize = (): void => {
        upscaler.resize(link.state.scalerBackingWidth, link.state.scalerBackingHeight);
    };
    registerCanvasPresenter(source as unknown as HTMLCanvasElement, () => upscaler.requestFrame());
    link.on(PageMessage.State, resize);
    resize();
}

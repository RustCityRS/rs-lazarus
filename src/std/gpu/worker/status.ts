// Copied by rs-lazarus from its std/src/gpu/worker/status.ts into the Old School RuneScape (rev
// 116) client (built 2016-06-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderBackend } from './connection';
import { Control, type RenderRing } from './ring';

const workers = new WeakMap<Element, { input: HTMLCanvasElement; backend: RenderBackend; ring: RenderRing }>();

/** A render worker has acknowledged the transferred AWT drawable and can present on this overlay. */
export function identifyWorkerSurface(input: HTMLCanvasElement, surface: HTMLCanvasElement, backend: RenderBackend, ring: RenderRing): void {
    workers.set(surface, { input, backend, ring });
}

/** DevTools live expression for the applet's visible worker and its completed WebGPU presents. */
export function exposeRenderWorkerStatus(canvas: HTMLCanvasElement): void {
    const win = canvas.ownerDocument.defaultView;
    if (!win) return;
    Object.defineProperty(win, 'lazarusRenderWorker', {
        configurable: true,
        get(): string {
            for (let element = canvas.nextElementSibling; element; element = element.nextElementSibling) {
                const worker = workers.get(element);
                if (!worker || worker.input !== canvas || (element as HTMLElement).style.display === 'none') continue;
                const backend = worker.backend === RenderBackend.OpenGL ? 'OpenGL' : 'DirectX';
                const control = worker.ring.control;
                if (Atomics.load(control, Control.Failed)) return backend + ' worker failed';
                const frames = Atomics.load(control, Control.Presented) >>> 0;
                return backend + ' worker (' + frames + ' frames presented)';
            }
            return 'off';
        },
    });
}

import { Control, type RenderRing } from './ring';

type Backend = 'OpenGL' | 'DirectX';
const workers = new WeakMap<Element, { input: HTMLCanvasElement; backend: Backend; ring: RenderRing }>();

/** A render worker has acknowledged the transferred AWT drawable and can present on this overlay. */
export function identifyWorkerSurface(input: HTMLCanvasElement, surface: HTMLCanvasElement, backend: Backend, ring: RenderRing): void {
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
                const control = worker.ring.control;
                if (Atomics.load(control, Control.Failed)) return worker.backend + ' worker failed';
                const frames = Atomics.load(control, Control.Presented) >>> 0;
                return worker.backend + ' worker (' + frames + ' frames presented)';
            }
            return 'off';
        },
    });
}

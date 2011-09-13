// Copied by rs-lazarus from its std/src/gpu/WorkerGlCanvas.ts into the RuneScape 2 (rev 664) client
// (built 2011-09-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { PageMessage, type PageState } from '../web/page-link';
import type { GlCanvas } from './compat';
import { releasePresenter } from './Presenter';

/** The part of the page display link used by the GL drawable and dedicated render workers. */
interface CanvasHost {
    readonly state: Pick<PageState, 'glBackingWidth' | 'glBackingHeight'>;
    post(message: { t: PageMessage.GlSurface; visible: boolean }): void;
}

/** The worker's logical and backing dimensions start with the transfer and advance in graphics command order. */
export function transferredGlSurface(canvas: OffscreenCanvas, sizes: Int32Array) {
    const [width, height, glBackingWidth, glBackingHeight] = sizes;
    const state = { width, height, glBackingWidth, glBackingHeight };
    const surface = new WorkerGlCanvas(canvas, state, { state, post() {} });
    return Object.assign(state, { surface });
}

// The WebGPU surface for a client running in a worker: the page lays a canvas over the client's
// own and hands it over as an OffscreenCanvas (see `web/page-host.ts`), so this is the worker's
// counterpart of BrowserGlCanvas. The GL window is the client canvas's size; the backing store
// has the device-pixel size the page measures for it; showing and hiding it is up to the page.
export default class WorkerGlCanvas implements GlCanvas {
    private context: GPUCanvasContext | null = null;
    private visible: boolean | null = null;
    private disposed = false;
    /** The surface's size as last set: asked for several times a draw, so not read back from it. */
    private backingWidth: number;
    private backingHeight: number;

    constructor(
        private readonly surface: OffscreenCanvas,
        private input: { readonly width: number; readonly height: number },
        private readonly link: CanvasHost,
    ) {
        this.backingWidth = surface.width;
        this.backingHeight = surface.height;
    }

    setVisible(visible: boolean): void {
        if (this.disposed || this.visible === visible) {
            return;
        }
        this.visible = visible;
        this.link.post({ t: PageMessage.GlSurface, visible });
    }

    isDisplayable(): boolean {
        return !this.disposed;
    }

    getSize(): { width: number; height: number } {
        return { width: this.getWidth(), height: this.getHeight() };
    }

    getWidth(): number {
        return this.input.width;
    }

    getHeight(): number {
        return this.input.height;
    }

    getBackingWidth(): number {
        this.syncBacking();
        return this.backingWidth;
    }

    getBackingHeight(): number {
        this.syncBacking();
        return this.backingHeight;
    }

    /** Resizes the surface to the size the page last measured for it. */
    private syncBacking(): void {
        const w = Math.max(1, this.link.state.glBackingWidth | 0);
        const h = Math.max(1, this.link.state.glBackingHeight | 0);
        if (w !== this.backingWidth) {
            this.surface.width = w;
            this.backingWidth = w;
        }
        if (h !== this.backingHeight) {
            this.surface.height = h;
            this.backingHeight = h;
        }
    }

    getContext(kind: 'webgpu'): GPUCanvasContext | null {
        if (this.disposed) {
            return null;
        }
        this.syncBacking();
        this.context ??= this.surface.getContext(kind) as GPUCanvasContext | null;
        return this.context;
    }

    setInput(input: { readonly width: number; readonly height: number }): void {
        this.input = input;
    }

    dispose(): void {
        if (this.disposed) {
            return;
        }
        this.setVisible(false);
        this.disposed = true;
        releasePresenter(this);
        try {
            this.context?.unconfigure();
        } catch {
            // ignore teardown errors on a lost WebGPU canvas context
        }
        this.context = null;
    }
}

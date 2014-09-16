// Copied by rs-lazarus from its std/src/gpu/BrowserGlCanvas.ts into the RuneScape 3 (rev 823)
// client (built 2014-09-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderBackend } from './worker/connection';
import { canvasContentBounds } from '../web/canvas-bounds';
import { notifyFirstCanvasPresent } from '../web/awt-host';
import type { GlCanvas } from './compat';
import type SurfaceTargets from './SurfaceTargets';
import { releasePresenter } from './Presenter';
import { identifyWorkerSurface } from './worker/status';
import type { RenderRing } from './worker/ring';

// Browser host for tf's AWT drawable. The existing canvas keeps its 2D context and owns mouse and keyboard input.
export default class BrowserGlCanvas implements GlCanvas {
    private readonly surface: HTMLCanvasElement;
    private input: HTMLCanvasElement;
    private resize: ResizeObserver | null = null;
    private mutation: MutationObserver | null = null;
    private context: GPUCanvasContext | null = null;
    private disposed = false;
    private visible = true;
    private readonly layoutStyles = new WeakMap<HTMLElement, string>();
    private reportSize?: (w: number, h: number, backingW: number, backingH: number) => void;
    private lastSyncedW = -1;
    private lastSyncedH = -1;
    private readonly onMutation = (records: MutationRecord[]): void => {
        if (this.disposed) {
            return;
        }
        let layoutChanged = false;
        for (const record of records) {
            if (record.type === 'attributes' && record.attributeName === 'style') {
                const element = record.target as HTMLElement;
                const key = this.layoutKey(element);
                if (key === this.layoutStyles.get(element)) {
                    continue;
                }
                this.layoutStyles.set(element, key);
            }
            layoutChanged = true;
        }
        if (layoutChanged) {
            this.sync();
        }
    };
    readonly sync = (): void => {
        if (this.disposed) {
            return;
        }
        const input = this.input;
        const surface = this.surface;
        const view = input.ownerDocument.defaultView;
        if (!view || !input.isConnected) {
            surface.remove();
            return;
        }
        if (input.nextSibling !== surface) {
            input.after(surface);
        }
        this.lastSyncedW = input.width;
        this.lastSyncedH = input.height;

        const css = view.getComputedStyle(input);
        const style = surface.style;
        if (style.zIndex !== '2') {
            style.zIndex = '2';
        }
        if (style.visibility !== css.visibility) {
            style.visibility = css.visibility;
        }
        if (!this.visible || css.display === 'none') {
            if (style.display !== 'none') {
                style.display = 'none';
            }
            return;
        }
        if (style.display !== 'block') {
            style.display = 'block';
        }
        const bounds = canvasContentBounds(input, css);
        const dpr = view.devicePixelRatio || 1;
        const cssW = bounds.width > 0 ? bounds.width : input.width;
        const cssH = bounds.height > 0 ? bounds.height : input.height;
        // The surface covers every device pixel the canvas touches: its edges snap outward. Rounding them to the
        // nearest pixel instead moves a canvas centred on a half pixel's surface right and down, and the page's
        // last 2D frame shows through along the top and left edges.
        const edge = 1 / 64;
        const deviceLeft = Math.floor(bounds.left * dpr + edge);
        const deviceTop = Math.floor(bounds.top * dpr + edge);
        const deviceRight = Math.max(deviceLeft + 1, Math.ceil((bounds.left + cssW) * dpr - edge));
        const deviceBottom = Math.max(deviceTop + 1, Math.ceil((bounds.top + cssH) * dpr - edge));
        const maxDim = 4096;
        let backingW = deviceRight - deviceLeft;
        let backingH = deviceBottom - deviceTop;
        if (backingW > maxDim || backingH > maxDim) {
            const scale = maxDim / Math.max(backingW, backingH);
            backingW = Math.max(1, Math.round(backingW * scale));
            backingH = Math.max(1, Math.round(backingH * scale));
        }
        if (this.reportSize) {
            this.reportSize(input.width, input.height, backingW, backingH);
        } else {
            if (surface.width !== backingW) {
                surface.width = backingW;
            }
            if (surface.height !== backingH) {
                surface.height = backingH;
            }
        }

        // Both elements share their ancestor transforms and scroll containers. Measure the surface's actual origin
        // so this also works when its CSS containing block is further up the tree than its immediate parent.
        const current = surface.getBoundingClientRect();
        const width = parseFloat(style.width) || 0;
        const height = parseFloat(style.height) || 0;
        const curLeft = parseFloat(style.left) || 0;
        const curTop = parseFloat(style.top) || 0;
        const parentScaleX = width > 0 && current.width > 0 ? current.width / width : 1;
        const parentScaleY = height > 0 && current.height > 0 ? current.height / height : 1;
        const snapLeft = deviceLeft / dpr;
        const snapTop = deviceTop / dpr;
        const snapWidth = (deviceRight - deviceLeft) / dpr;
        const snapHeight = (deviceBottom - deviceTop) / dpr;
        const left = curLeft + (snapLeft - current.left) / parentScaleX;
        const top = curTop + (snapTop - current.top) / parentScaleY;
        const nextWidth = snapWidth / parentScaleX;
        const nextHeight = snapHeight / parentScaleY;
        if (Math.abs(curLeft - left) > 1 / 64) {
            style.left = left + 'px';
        }
        if (Math.abs(curTop - top) > 1 / 64) {
            style.top = top + 'px';
        }
        if (Math.abs(width - nextWidth) > 1 / 64) {
            style.width = nextWidth + 'px';
        }
        if (Math.abs(height - nextHeight) > 1 / 64) {
            style.height = nextHeight + 'px';
        }

        // An absolute element escapes the overflow clips between its parent and its containing block. Restore
        // those clips without positioning the host's ancestors or changing the layout of their other children.
        const x = bounds.left;
        const y = bounds.top;
        let clipLeft = 0,
            clipRight = 0,
            clipTop = 0,
            clipBottom = 0;
        const containingBlock = surface.offsetParent;
        for (let node = input.parentElement; node && node !== containingBlock; node = node.parentElement) {
            const rule = view.getComputedStyle(node);
            if (rule.overflowX === 'visible' && rule.overflowY === 'visible') {
                continue;
            }
            const rect = node.getBoundingClientRect();
            if (rule.overflowX !== 'visible' && node.offsetWidth > 0) {
                const scale = rect.width / node.offsetWidth;
                const start = rect.left + node.clientLeft * scale;
                clipLeft = Math.max(clipLeft, (start - x) / parentScaleX);
                clipRight = Math.max(clipRight, nextWidth - (start + node.clientWidth * scale - x) / parentScaleX);
            }
            if (rule.overflowY !== 'visible' && node.offsetHeight > 0) {
                const scale = rect.height / node.offsetHeight;
                const start = rect.top + node.clientTop * scale;
                clipTop = Math.max(clipTop, (start - y) / parentScaleY);
                clipBottom = Math.max(clipBottom, nextHeight - (start + node.clientHeight * scale - y) / parentScaleY);
            }
        }
        const clip = clipLeft || clipRight || clipTop || clipBottom ? 'inset(' + [clipTop, clipRight, clipBottom, clipLeft].join('px ') + 'px)' : 'none';
        if (style.clipPath !== clip) {
            style.clipPath = clip;
        }
    };

    constructor(input: HTMLCanvasElement) {
        this.input = input;
        this.surface = input.ownerDocument.createElement('canvas');
        this.surface.setAttribute('aria-hidden', 'true');
        this.surface.inert = true;
        this.surface.style.cssText = 'all:initial;position:absolute;display:block;box-sizing:content-box;left:0;top:0;width:1px;height:1px;pointer-events:none;image-rendering:pixelated';
        this.observe();
        this.sync();
    }

    setVisible(visible: boolean): void {
        this.visible = visible;
        if (this.disposed) {
            return;
        }
        if (!visible) {
            this.surface.style.display = 'none';
        } else {
            notifyFirstCanvasPresent(this.input);
            this.sync();
        }
    }

    isDisplayable(): boolean {
        if (this.disposed || !this.input.isConnected) {
            return false;
        }
        if (!this.surface.isConnected) {
            this.sync();
        }
        return this.surface.isConnected;
    }

    getSize(): { width: number; height: number } {
        return { width: this.getWidth(), height: this.getHeight() };
    }

    // Logical GL window dimensions (`input.width` x `input.height`) seen by the Java client, while
    // `getBackingWidth()`/`getBackingHeight()` expose the physical display-pixel backing size of the
    // WebGPU overlay so WebGPU renders 3D/2D directly at full display resolution (internal supersampling).
    getWidth(): number {
        const w = this.input.width;
        const h = this.input.height;
        if (w !== this.lastSyncedW || h !== this.lastSyncedH) {
            this.sync();
        }
        return w;
    }

    getHeight(): number {
        const w = this.input.width;
        const h = this.input.height;
        if (w !== this.lastSyncedW || h !== this.lastSyncedH) {
            this.sync();
        }
        return h;
    }

    getBackingWidth(): number {
        const w = this.input.width;
        const h = this.input.height;
        if (w !== this.lastSyncedW || h !== this.lastSyncedH) {
            this.sync();
        }
        return this.surface.width;
    }

    getBackingHeight(): number {
        const w = this.input.width;
        const h = this.input.height;
        if (w !== this.lastSyncedW || h !== this.lastSyncedH) {
            this.sync();
        }
        return this.surface.height;
    }

    /** The AWT drawable's logical and backing dimensions for one WebGPU draw. */
    sizeTargets(targets: SurfaceTargets, supersample: boolean): void {
        const w = this.input.width;
        const h = this.input.height;
        if (w !== this.lastSyncedW || h !== this.lastSyncedH) {
            this.sync();
        }
        targets.ensureSize(supersample ? this.surface.width : w, supersample ? this.surface.height : h, w, h);
    }

    getContext(kind: 'webgpu'): GPUCanvasContext | null {
        if (!this.isDisplayable()) {
            return null;
        }
        this.context ??= this.surface.getContext(kind);
        return this.context;
    }

    setInput(input: HTMLCanvasElement): void {
        if (this.disposed || this.input === input) {
            return;
        }
        this.unobserve();
        this.input = input;
        this.observe();
        this.sync();
    }

    /** Gives the render worker the backing store while the page handles CSS positioning and AWT input. */
    transfer(reportSize: (w: number, h: number, backingW: number, backingH: number) => void): OffscreenCanvas {
        const surface = this.surface.transferControlToOffscreen();
        this.reportSize = reportSize;
        reportSize(this.input.width, this.input.height, surface.width, surface.height);
        return surface;
    }

    /** Successful GL drawable or D3D device creation makes this overlay available to the page's worker status. */
    identifyWorker(backend: RenderBackend, ring: RenderRing): void {
        identifyWorkerSurface(this.input, this.surface, backend, ring);
    }

    /** Inline styles that can affect the WebGPU overlay. The native cursor can change on any observed ancestor. */
    private layoutKey(element: HTMLElement): string {
        const style = element.style;
        let key = '';
        for (let i = 0; i < style.length; i++) {
            const name = style.item(i);
            if (name !== 'cursor') {
                key += name + ':' + style.getPropertyValue(name) + '!' + style.getPropertyPriority(name) + ';';
            }
        }
        return key;
    }

    private observe(): void {
        const view = this.input.ownerDocument.defaultView;
        if (!view) {
            return;
        }
        view.addEventListener('resize', this.sync);
        view.addEventListener('scroll', this.sync, true);
        if (typeof ResizeObserver !== 'undefined') {
            this.resize = new ResizeObserver(this.sync);
        }
        if (typeof MutationObserver !== 'undefined') {
            this.mutation = new MutationObserver(this.onMutation);
        }
        for (let node: HTMLElement | null = this.input; node !== null; node = node.parentElement) {
            this.layoutStyles.set(node, this.layoutKey(node));
            this.resize?.observe(node);
            this.mutation?.observe(node, { attributes: true, childList: node === this.input.parentElement });
        }
    }

    private unobserve(): void {
        const view = this.input.ownerDocument.defaultView;
        view?.removeEventListener('resize', this.sync);
        view?.removeEventListener('scroll', this.sync, true);
        this.resize?.disconnect();
        this.mutation?.disconnect();
        this.resize = null;
        this.mutation = null;
    }

    dispose(): void {
        if (this.disposed) {
            return;
        }
        this.disposed = true;
        this.unobserve();
        releasePresenter(this);
        try {
            this.context?.unconfigure();
        } catch {
            // ignore teardown errors on a lost/detached WebGPU canvas context
        }
        this.context = null;
        this.surface.remove();
    }
}

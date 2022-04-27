// Copied by rs-lazarus from its std/src/web/awt-host.ts into the Old School RuneScape (rev 205)
// client (built 2022-04-27), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { refreshCanvasCursor } from './canvas-cursor';
import { pageLink } from './page-link';
import { perfPresented } from './perf-overlay';
import type { Dimension } from '../java/awt/Dimension';

const canvasPresenters = new WeakMap<HTMLCanvasElement, (resized: boolean) => void>();
const paintWaiters = new Map<HTMLCanvasElement, Set<() => void>>();

export interface DrawnStringEntry {
    x: number;
    y: number;
    left: number;
    top: number;
    right: number;
    bottom: number;
    key: string;
}

export const canvasDrawnStrings = new WeakMap<HTMLCanvasElement, DrawnStringEntry[]>();

export function invalidateDrawnStrings(
    canvas: HTMLCanvasElement | undefined,
    left: number,
    top: number,
    width: number,
    height: number,
): void {
    if (!canvas) return;
    const list = canvasDrawnStrings.get(canvas);
    if (!list || list.length === 0) return;
    const right = left + width;
    const bottom = top + height;
    if (left <= 0 && top <= 0 && right >= canvas.width && bottom >= canvas.height) {
        list.length = 0;
        return;
    }
    for (let i = list.length - 1; i >= 0; i--) {
        const e = list[i];
        if (e.left < right && e.right > left && e.top < bottom && e.bottom > top) {
            list.splice(i, 1);
        }
    }
}

/** Registers a display presenter (e.g. WebGPU scaler) notified whenever a canvas is painted or resized. */
export function registerCanvasPresenter(
    canvas: HTMLCanvasElement,
    callback: (resized: boolean) => void,
): void {
    canvasPresenters.set(canvas, callback);
}

/** Unregisters a previously registered display presenter. */
export function unregisterCanvasPresenter(canvas: HTMLCanvasElement): void {
    canvasPresenters.delete(canvas);
}

/** Run once after the next paint, outside the client's draw call. */
export function afterCanvasPaint(canvas: HTMLCanvasElement, callback: () => void): () => void {
    let waiters = paintWaiters.get(canvas);
    if (!waiters) {
        waiters = new Set();
        paintWaiters.set(canvas, waiters);
    }
    waiters.add(callback);
    return () => {
        waiters.delete(callback);
        if (!waiters.size && paintWaiters.get(canvas) === waiters) paintWaiters.delete(canvas);
    };
}

export function notifyCanvasPresented(ctx: CanvasRenderingContext2D | null, resized = false): void {
    const canvas = ctx?.canvas;
    if (!canvas) return;
    if (canvas === primaryHostCanvas) perfPresented();
    notifyFirstCanvasPresent(canvas);
    canvasPresenters.get(canvas)?.(resized);
    if (paintWaiters.size && !resized) {
        const waiters = paintWaiters.get(canvas);
        if (waiters) {
            paintWaiters.delete(canvas);
            queueMicrotask(() => {
                for (const callback of waiters) callback();
            });
        }
    }
}

export function notifyCanvasResized(canvas: HTMLCanvasElement): void {
    canvasDrawnStrings.delete(canvas);
    canvasPresenters.get(canvas)?.(true);
    refreshCanvasCursor(canvas);
}

/** Primary browser host `<canvas>` registered by `Applet.configureHost`, shared with fullscreen `Frame`s. */
let primaryHostCanvas: HTMLCanvasElement | null = null;
/** One-shot callback fired the first time the primary host canvas paints or shows a GL surface. */
let firstPresentCallback: (() => void) | null = null;
/** Suppresses spurious canvas `blur` events while the browser transitions into fullscreen. */
let suppressFocusLostUntil = 0;

export function getPrimaryHostCanvas(): HTMLCanvasElement | null {
    return primaryHostCanvas;
}

export function setPrimaryHostCanvas(canvas: HTMLCanvasElement | null): void {
    primaryHostCanvas = canvas;
}

export function onFirstCanvasPresent(callback: (() => void) | null): void {
    firstPresentCallback = callback;
}

export function notifyFirstCanvasPresent(canvas: HTMLCanvasElement | OffscreenCanvas | null): void {
    if (firstPresentCallback === null || canvas === null || canvas !== primaryHostCanvas) return;
    const cb = firstPresentCallback;
    firstPresentCallback = null;
    cb();
}

export function setSuppressFocusLostUntil(timestampMs: number): void {
    suppressFocusLostUntil = timestampMs;
}

export function isFocusLostSuppressed(): boolean {
    return typeof performance !== 'undefined' && performance.now() < suppressFocusLostUntil;
}

export function browserViewportSize(fallbackW: number, fallbackH: number): Dimension {
    // a worker knows the page's viewport from what the page reports
    const page = pageLink()?.state;
    if (typeof window === 'undefined' && page === undefined) {
        return { width: fallbackW | 0, height: fallbackH | 0 };
    }
    // In screen pixels, as the canvas is shown one screen pixel per canvas pixel (fitCanvasCss).
    const dpr = page?.devicePixelRatio ?? (window.devicePixelRatio || 1);
    const rawW = Math.max(1, Math.floor((page?.viewportWidth ?? window.innerWidth) * dpr));
    const rawH = Math.max(1, Math.floor((page?.viewportHeight ?? window.innerHeight) * dpr));
    // Preserve aspect ratio while guaranteeing RS's minimum playable bounds (765x503);
    // CanvasScaler scales the canvas to fit when the viewport is narrower/shorter.
    const minScale = Math.max(1, 765 / rawW, 503 / rawH);
    return {
        width: Math.max(765, Math.floor(rawW * minScale)) | 0,
        height: Math.max(503, Math.floor(rawH * minScale)) | 0,
    };
}

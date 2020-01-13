// Copied by rs-lazarus from its std/src/web/cursor-scale.ts into the Old School RuneScape (rev 188)
// client (built 2020-01-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Native cursors are sized in screen DIP. The game scaler works in device pixels, and the
// canvas box and input coordinates are in CSS pixels, which also include the browser's zoom.
const screenDensities = new WeakMap<Window, number>();
let densityImages: boolean | undefined;

export function pixelsPerCssPixel(win: Window): number {
    return (win.devicePixelRatio || 1) * (win.visualViewport?.scale || 1);
}

export function cursorDisplayScale(canvas: HTMLCanvasElement): { screenPixels: number; density: number } {
    const win = canvas.ownerDocument.defaultView!;
    const screenPixels = pixelsPerCssPixel(win);
    const density = screenDensities.get(win) ?? (win.devicePixelRatio || 1);
    densityImages ??= typeof CSS !== 'undefined' && CSS.supports('cursor', 'image-set(url("cursor.png") 2x), auto');
    return densityImages ? { screenPixels, density } : { screenPixels: screenPixels / density, density: 1 };
}

/** Reapply the active sprite when its displayed size or screen density changes, even with a stationary mouse. */
export function watchCursorDisplay(canvas: HTMLCanvasElement, refresh: () => void): () => void {
    const win = canvas.ownerDocument.defaultView!;
    if (!screenDensities.has(win)) screenDensities.set(win, win.devicePixelRatio || 1);
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(refresh) : null;
    observer?.observe(canvas);

    // Desktop zoom changes devicePixelRatio too. A trusted pointer's travel gives the zoom
    // directly: screen coordinates are DIP, client coordinates are CSS pixels. Keep the
    // measured monitor density across zooms so resizing works before the next mouse move.
    let anchor: PointerEvent | null = null;
    let windowX = win.screenX;
    let windowY = win.screenY;
    function measure(e: PointerEvent): void {
        if (!e.isTrusted || e.pointerType === 'touch') return;
        if (!anchor || windowX !== win.screenX || windowY !== win.screenY) {
            anchor = e;
            windowX = win.screenX;
            windowY = win.screenY;
            return;
        }
        const dx = e.clientX - anchor.clientX;
        const dy = e.clientY - anchor.clientY;
        const horizontal = Math.abs(dx) >= Math.abs(dy);
        const css = horizontal ? dx : dy;
        const screen = horizontal ? e.screenX - anchor.screenX : e.screenY - anchor.screenY;
        if (Math.abs(css) < 48 || screen / css <= 0) return;
        const pixels = css * pixelsPerCssPixel(win);
        const density = screenDensities.get(win)!;
        if (Math.abs(pixels / density - screen) > 1) {
            const measured = pixels / screen;
            // Screen coordinates can be rounded to whole DIP. Prefer a standard display
            // setting if it explains the measurement to within that rounding error.
            const quarter = Math.round(measured * 4) / 4;
            const next = quarter > 0 && Math.abs(pixels / quarter - screen) <= 1 ? quarter : measured;
            if (next !== density) {
                screenDensities.set(win, next);
                refresh();
            }
        }
        win.removeEventListener('pointermove', measure, true);
        anchor = null;
    }
    function resized(): void {
        anchor = null;
        win.addEventListener('pointermove', measure, true);
        refresh();
    }
    win.addEventListener('pointermove', measure, true);
    win.addEventListener('resize', resized);
    win.visualViewport?.addEventListener('resize', resized);
    return () => {
        observer?.disconnect();
        win.removeEventListener('pointermove', measure, true);
        win.removeEventListener('resize', resized);
        win.visualViewport?.removeEventListener('resize', resized);
    };
}

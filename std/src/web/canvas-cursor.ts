import type { Cursor, CursorImage } from '../java/awt/Cursor';

/**
 * Custom cursors on the page's canvas, kept custom right up to the edge of the window.
 *
 * Chrome drops a custom cursor (CSS `cursor: url(...)`) whenever its image is not entirely inside
 * the page, so that a page cannot paint over the browser's UI (Blink's EventHandler::SelectCursor).
 * On a JVM the cursor stays the game's until the pointer itself leaves the window. So near an edge
 * the cursor is handed to the browser cropped to the part of it that fits: the browser still draws
 * it (at the mouse's own rate, unlike anything the page could draw), and it reads as clipped by
 * the window.
 *
 * Chrome chooses the cursor for a mouse move before the page hears of that move, so the crop made
 * now is what the next move is judged by. It is made to fit where the pointer is and where it is
 * heading (its last step again); once the pointer rests, it is redone for exactly where it is.
 */
interface CanvasCursorState {
    cursor: Cursor | null;
    /** The pointer's last position in viewport coordinates, or null before it has moved. */
    pointer: { x: number; y: number } | null;
    /** Its last step, used as the guess for the next one. */
    step: { x: number; y: number };
    settle: ReturnType<typeof setTimeout> | null;
    /** Cropped versions of the current cursor's image, by crop, as CSS cursor values. */
    crops: Map<string, string>;
}

/** How long the pointer rests before the crop is redone for exactly where it is. */
const SETTLE_MS = 80;

const states = new WeakMap<HTMLCanvasElement, CanvasCursorState>();

/** Shows `cursor` (null: the default) whenever the pointer is over `canvas`. */
export function applyCanvasCursor(canvas: HTMLCanvasElement, cursor: Cursor | null): void {
    let state = states.get(canvas);
    if (state === undefined) {
        state = { cursor: null, pointer: null, step: { x: 0, y: 0 }, settle: null, crops: new Map() };
        states.set(canvas, state);
        const s = state;
        canvas.addEventListener('pointermove', (ev: PointerEvent) => {
            const previous = s.pointer;
            s.pointer = { x: ev.clientX, y: ev.clientY };
            s.step = previous === null ? { x: 0, y: 0 } : { x: ev.clientX - previous.x, y: ev.clientY - previous.y };
            update(canvas, s);
            if (s.settle !== null) clearTimeout(s.settle);
            s.settle = setTimeout(() => {
                s.settle = null;
                s.step = { x: 0, y: 0 };
                update(canvas, s);
            }, SETTLE_MS);
        });
    }
    if (state.cursor !== cursor) state.crops.clear();
    state.cursor = cursor;
    update(canvas, state);
}

function viewportSize(): { width: number; height: number } {
    const vv = typeof window !== 'undefined' ? window.visualViewport : null;
    if (vv) return { width: vv.width, height: vv.height };
    return { width: document.documentElement.clientWidth, height: document.documentElement.clientHeight };
}

/** The columns (or rows) of an image of `size` with its hotspot at `hot` that fit in [0, limit) at `at`. */
function fitting(at: number, hot: number, size: number, limit: number): [number, number] {
    const origin = at - hot;
    // One pixel of slack on the far side: positions can be fractional and Chrome floors them.
    return [Math.max(0, Math.ceil(-origin)), Math.min(size, Math.floor(limit - origin) - 1)];
}

function update(canvas: HTMLCanvasElement, state: CanvasCursorState): void {
    const css = cursorCss(state);
    if (canvas.style.cursor !== css) canvas.style.cursor = css;
}

function cursorCss(state: CanvasCursorState): string {
    const cursor = state.cursor;
    const image = cursor?.$image ?? null;
    const pointer = state.pointer;
    if (cursor === null || image === null || pointer === null) return cursor?.$css ?? '';

    const { width, height } = viewportSize();
    const next = { x: pointer.x + state.step.x, y: pointer.y + state.step.y };
    const [l0, r0] = fitting(pointer.x, image.hotX, image.width, width);
    const [l1, r1] = fitting(next.x, image.hotX, image.width, width);
    const [t0, b0] = fitting(pointer.y, image.hotY, image.height, height);
    const [t1, b1] = fitting(next.y, image.hotY, image.height, height);
    // The hotspot always stays: it is where the pointer is, which is inside the page.
    const left = Math.min(Math.max(l0, l1), image.hotX);
    const right = Math.max(Math.min(r0, r1), image.hotX + 1);
    const top = Math.min(Math.max(t0, t1), image.hotY);
    const bottom = Math.max(Math.min(b0, b1), image.hotY + 1);
    if (left === 0 && top === 0 && right === image.width && bottom === image.height) return cursor.$css ?? '';

    const key = `${left},${top},${right},${bottom}`;
    let css = state.crops.get(key);
    if (css === undefined) {
        css = cropCss(image, left, top, right, bottom);
        state.crops.set(key, css);
    }
    return css;
}

let cropCanvas: HTMLCanvasElement | null = null;

function cropCss(image: CursorImage, left: number, top: number, right: number, bottom: number): string {
    const w = right - left;
    const h = bottom - top;
    const rgba = new Uint8ClampedArray(w * h * 4);
    for (let y = 0; y < h; y++) {
        const from = ((top + y) * image.width + left) * 4;
        rgba.set(image.pixels.subarray(from, from + w * 4), y * w * 4);
    }
    cropCanvas ??= document.createElement('canvas');
    cropCanvas.width = w;
    cropCanvas.height = h;
    cropCanvas.getContext('2d')?.putImageData(new ImageData(rgba, w, h), 0, 0);
    return `url(${cropCanvas.toDataURL('image/png')}) ${image.hotX - left} ${image.hotY - top}, auto`;
}

/** A cursor picture as a PNG data URL (on the page). */
export function cursorImageUrl(rgba: Uint8ClampedArray, w: number, h: number): string {
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    if (ctx === null) return '';
    ctx.putImageData(new ImageData(new Uint8ClampedArray(rgba), w, h), 0, 0);
    return canvas.toDataURL('image/png');
}

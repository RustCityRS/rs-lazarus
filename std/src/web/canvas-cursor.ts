import type { Cursor, CursorImage } from '../java/awt/Cursor';

type Span = readonly [number, number];

interface Picture {
    image: CursorImage;
    rows: Span[];
    columns: Span[];
    pixels: ImageData;
    crops: Map<string, string>;
    fullAndSides: string;
    fallback: string;
    css: string;
    complete: boolean;
}

interface LargeCursor {
    picture: Picture | null;
    x: number;
    y: number;
    region: string;
}

const pictures = new Map<string, Picture>();
const shown = new WeakMap<HTMLElement, Picture>();
const largeCursors = new WeakMap<HTMLElement, LargeCursor>();
// Chromium's limit for a web cursor candidate is 128 DIP. Always offer the original first.
const MAX_NATIVE_SIZE = 128;

/** Uses the active AWT sprite in the standalone game's margins as well as on the game. */
export function applyCanvasCursor(canvas: HTMLCanvasElement, cursor: Cursor | null): void {
    const surface = canvas.hasAttribute('data-page-cursor') ? canvas.ownerDocument.documentElement : canvas;
    const image = cursor?.$image;
    let tracked = largeCursors.get(surface);
    if (!image) {
        shown.delete(surface);
        if (tracked) tracked.picture = null;
        if (surface !== canvas) surface.style.cursor = '';
        canvas.style.cursor = cursor?.$css ?? '';
        return;
    }
    if (surface !== canvas) canvas.style.cursor = '';
    const picture = nativePicture(image);
    if (shown.get(surface) === picture) return;
    shown.set(surface, picture);
    if (picture.complete) {
        if (tracked) tracked.picture = null;
        surface.style.cursor = picture.css;
        return;
    }
    tracked ??= trackLargeCursor(surface);
    tracked.picture = picture;
    tracked.region = '';
    updateLargeCursor(surface, tracked);
}

// Successively shorter spans that still contain the hotspot. The browser tests them in this order.
function edgeSpans(size: number, hot: number): Span[] {
    const result: Span[] = [];
    for (let n = Math.min(size - 1, MAX_NATIVE_SIZE); n > 0; n--) {
        if (hot < n) result.push([0, n]);
        if (hot >= size - n) result.push([size - n, size]);
    }
    return result;
}

function nativePicture(image: CursorImage): Picture {
    const full = `url(${image.url}) ${image.hotX} ${image.hotY}`;
    const cached = pictures.get(full);
    if (cached) {
        pictures.delete(full);
        pictures.set(full, cached);
        return cached;
    }
    const { width, height, hotX, hotY } = image;
    const picture: Picture = {
        image, rows: edgeSpans(height, hotY), columns: edgeSpans(width, hotX),
        pixels: new ImageData(new Uint8ClampedArray(image.pixels), width, height), crops: new Map(),
        fullAndSides: full, fallback: 'auto', css: '',
        complete: width <= MAX_NATIVE_SIZE && height <= MAX_NATIVE_SIZE && width * height <= 32 * 32,
    };
    const sides = [full];
    if (height <= MAX_NATIVE_SIZE) {
        for (const [l, r] of picture.columns) sides.push(cropCss(picture, l, 0, r, height));
    }
    if (width <= MAX_NATIVE_SIZE) {
        for (const [t, b] of picture.rows) sides.push(cropCss(picture, 0, t, width, b));
    }
    picture.fullAndSides = sides.join(', ');
    const fallback = new Set<string>();
    if (!picture.complete) {
        for (const [l, r] of [[0, hotX + 1], [hotX, width]]) {
            for (const [t, b] of [[0, hotY + 1], [hotY, height]]) {
                if (r - l < width && b - t < height && r - l <= MAX_NATIVE_SIZE && b - t <= MAX_NATIVE_SIZE) {
                    fallback.add(cropCss(picture, l, t, r, b));
                }
            }
        }
        const w = Math.min(width, 32);
        const h = Math.min(height, 32);
        const l = Math.max(0, Math.min(width - w, hotX - (w >> 1)));
        const t = Math.max(0, Math.min(height - h, hotY - (h >> 1)));
        fallback.add(cropCss(picture, l, t, l + w, t + h));
    }
    // Even a viewport narrower than the sprite on both sides can show the hotspot.
    if (!picture.complete || (hotX > 0 && hotX < width - 1) || (hotY > 0 && hotY < height - 1)) {
        fallback.add(cropCss(picture, hotX, hotY, hotX + 1, hotY + 1));
    }
    fallback.add('auto');
    picture.fallback = [...fallback].join(', ');
    // A moving pointer can be several pixels ahead of pointermove. A CSS pixel can also cover
    // a different distance from a native cursor pixel at browser zoom. Give the browser the
    // unscaled strips and corner crops so it picks the largest one that actually fits.
    if (picture.complete) {
        for (const [l, r] of picture.columns) {
            for (const [t, b] of picture.rows) sides.push(cropCss(picture, l, t, r, b));
        }
        picture.crops.clear();
    }
    sides.push(picture.fallback);
    picture.css = sides.join(', ');
    // AWT can create a fresh object for the same cursor whenever the hovered action changes.
    if (pictures.size >= 4) pictures.delete(pictures.keys().next().value!);
    pictures.set(full, picture);
    return picture;
}

function trackLargeCursor(surface: HTMLElement): LargeCursor {
    const state: LargeCursor = { picture: null, x: -1, y: -1, region: '' };
    largeCursors.set(surface, state);
    const refresh = () => updateLargeCursor(surface, state);
    const move = (e: PointerEvent) => {
        if (e.pointerType === 'touch') return;
        state.x = e.clientX;
        state.y = e.clientY;
        refresh();
    };
    surface.addEventListener('pointerenter', move);
    surface.addEventListener('pointermove', move);
    surface.addEventListener('pointerleave', () => {
        state.x = state.y = -1;
        refresh();
    });
    if (surface === surface.ownerDocument.documentElement) {
        const win = surface.ownerDocument.defaultView;
        win?.addEventListener('resize', refresh);
        win?.visualViewport?.addEventListener('resize', refresh);
        win?.visualViewport?.addEventListener('scroll', refresh);
    }
    return state;
}

function updateLargeCursor(surface: HTMLElement, state: LargeCursor): void {
    const pic = state.picture;
    if (!pic) return;
    const { width, height, hotX, hotY } = pic.image;
    const doc = surface.ownerDocument;
    const view = doc.defaultView?.visualViewport;
    const x = state.x - (view?.offsetLeft ?? 0);
    const y = state.y - (view?.offsetTop ?? 0);
    const vw = view?.width ?? doc.documentElement.clientWidth;
    const vh = view?.height ?? doc.documentElement.clientHeight;
    const right = x >= vw / 2;
    const bottom = y >= vh / 2;
    const dx = right ? vw - x : x;
    const dy = bottom ? vh - y : y;
    // Away from corners, the full set of single-edge strips already covers every zoom.
    if (x < 0 || y < 0 || dx > 4 * width || dy > 4 * height) {
        if (state.region !== 'sides') surface.style.cursor = pic.css;
        state.region = 'sides';
        return;
    }

    // For a larger sprite, avoid building a quadratic table. Both distances scale by the
    // same zoom. Only pairs in this range of width/height ratios can meet this corner.
    const band = dy > 0 ? Math.floor(Math.log2(dx / dy) * 16) : Infinity;
    const key = `${right}/${bottom}/${band}`;
    if (key === state.region) return;
    state.region = key;
    const low = 2 ** (band / 16);
    const high = 2 ** ((band + 1) / 16);
    const options = [pic.fullAndSides];
    for (const [l, r] of pic.columns) {
        if ((l === 0) !== right) continue;
        const across = right ? r - hotX : hotX - l;
        for (const [t, b] of pic.rows) {
            if ((t === 0) !== bottom) continue;
            const down = bottom ? b - hotY : hotY - t;
            // Allow a pixel of rounding at both the hotspot and the viewport boundary.
            if (across - 1 > (down + 1) * high || (down > 1 && across + 1 < (down - 1) * low)) continue;
            options.push(cropCss(pic, l, t, r, b));
        }
    }
    options.push(pic.fallback);
    surface.style.cursor = options.join(', ');
    if (pic.crops.size > 1024) pic.crops.clear();
}

let cropCanvas: HTMLCanvasElement | null = null;

function cropCss(pic: Picture, left: number, top: number, right: number, bottom: number): string {
    const key = `${left},${top},${right},${bottom}`;
    const cached = pic.crops.get(key);
    if (cached !== undefined) return cached;
    cropCanvas ??= document.createElement('canvas');
    if (cropCanvas.width !== right - left) cropCanvas.width = right - left;
    if (cropCanvas.height !== bottom - top) cropCanvas.height = bottom - top;
    cropCanvas.getContext('2d', { willReadFrequently: true })?.putImageData(pic.pixels, -left, -top);
    const css = `url(${cropCanvas.toDataURL('image/png')}) ${pic.image.hotX - left} ${pic.image.hotY - top}`;
    pic.crops.set(key, css);
    return css;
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

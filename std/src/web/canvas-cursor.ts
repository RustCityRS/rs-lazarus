import type { Cursor, CursorImage } from '../java/awt/Cursor';
import { cursorDisplayScale, pixelsPerCssPixel, watchCursorDisplay } from './cursor-scale';

type Span = readonly [number, number];

interface Picture {
    image: CursorImage;
    density: number;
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
type Size = { readonly width: number; readonly height: number };
const active = new WeakMap<HTMLCanvasElement, { image: CursorImage; size: Size; surface: HTMLElement; stop(): void }>();
// Chromium's limit for a web cursor candidate is 128 device-independent pixels.
const MAX_NATIVE_SIZE = 128;

/** Uses the active AWT sprite in the standalone game's margins as well as on the game. */
export function applyCanvasCursor(canvas: HTMLCanvasElement, cursor: Cursor | null, size: Size = canvas): void {
    const surface = canvas.hasAttribute('data-page-cursor') ? canvas.ownerDocument.documentElement : canvas;
    const image = cursor?.$image;
    const current = active.get(canvas);
    if (!image) {
        current?.stop();
        active.delete(canvas);
        shown.delete(surface);
        const tracked = largeCursors.get(surface);
        if (tracked) tracked.picture = null;
        if (surface !== canvas) surface.style.cursor = '';
        canvas.style.cursor = cursor?.$css ?? '';
        return;
    }
    if (surface !== canvas) canvas.style.cursor = '';
    if (current) {
        current.image = image;
        current.size = size;
        current.surface = surface;
    } else {
        const stop = watchCursorDisplay(canvas, () => refreshCanvasCursor(canvas));
        active.set(canvas, { image, size, surface, stop });
    }
    refreshCanvasCursor(canvas);
}

/** Also called when AWT changes the logical size without changing the displayed box. */
export function refreshCanvasCursor(canvas: HTMLCanvasElement): void {
    const current = active.get(canvas);
    if (!current) return;
    const { image, size, surface } = current;
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height || !size.width || !size.height) return;
    const { screenPixels, density } = cursorDisplayScale(canvas);
    const scale = Math.min(rect.width / size.width, rect.height / size.height) * screenPixels;
    const picture = nativePicture(image, scale, density);
    if (shown.get(surface) === picture) return;
    shown.set(surface, picture);
    // Keep the last pointer position even for a small sprite. A resize can switch to
    // the larger corner crops while the pointer stays still.
    const tracked = largeCursors.get(surface) ?? trackLargeCursor(surface);
    if (picture.complete) {
        tracked.picture = null;
        surface.style.cursor = picture.css;
        return;
    }
    tracked.picture = picture;
    tracked.region = '';
    updateLargeCursor(surface, tracked);
}

// Successively shorter spans that still contain the hotspot. The browser tests them in this order.
function edgeSpans(size: number, hot: number, limit: number): Span[] {
    const result: Span[] = [];
    for (let n = Math.min(size - 1, limit); n > 0; n--) {
        if (hot < n) result.push([0, n]);
        if (hot >= size - n) result.push([size - n, size]);
    }
    return result;
}

function nativePicture(source: CursorImage, scale: number, screenDensity: number): Picture {
    const longest = Math.max(source.width, source.height);
    // Limit magnification to a whole native cursor. Originally oversize AWT pictures keep
    // their existing hotspot-centred fallback at native scale.
    const maxScale = Math.max(1, MAX_NATIVE_SIZE * screenDensity / longest);
    const dipScale = Math.min(scale, maxScale) / screenDensity;
    // A CUR directory can describe up to 256 pixels. Keep the displayed size when using a lower resolution.
    const density = Math.min(screenDensity, 256 / Math.min(MAX_NATIVE_SIZE, longest * dipScale));
    const width = Math.max(1, Math.round(source.width * dipScale * density));
    const height = Math.max(1, Math.round(source.height * dipScale * density));
    const key = `${source.url} ${source.hotX} ${source.hotY} ${width}x${height}@${density}`;
    const cached = pictures.get(key);
    if (cached) {
        pictures.delete(key);
        pictures.set(key, cached);
        return cached;
    }
    const image = scaleCursorImage(source, width, height);
    const { hotX, hotY } = image;
    const limit = Math.round(MAX_NATIVE_SIZE * density);
    const full = nativeCss(image.url, width, height, hotX, hotY, density);
    const picture: Picture = {
        image, density, rows: edgeSpans(height, hotY, limit), columns: edgeSpans(width, hotX, limit),
        pixels: new ImageData(new Uint8ClampedArray(image.pixels), width, height), crops: new Map(),
        fullAndSides: full, fallback: 'auto', css: '',
        complete: width <= limit && height <= limit && width * height <= 32 * 32,
    };
    const sides = [full];
    if (height <= limit) {
        for (const [l, r] of picture.columns) sides.push(cropCss(picture, l, 0, r, height));
    }
    if (width <= limit) {
        for (const [t, b] of picture.rows) sides.push(cropCss(picture, 0, t, width, b));
    }
    picture.fullAndSides = sides.join(', ');
    const fallback = new Set<string>();
    if (!picture.complete) {
        for (const [l, r] of [[0, hotX + 1], [hotX, width]]) {
            for (const [t, b] of [[0, hotY + 1], [hotY, height]]) {
                if (r - l < width && b - t < height && r - l <= limit && b - t <= limit) {
                    fallback.add(cropCss(picture, l, t, r, b));
                }
            }
        }
        const w = Math.min(width, Math.max(1, Math.round(32 * density)));
        const h = Math.min(height, Math.max(1, Math.round(32 * density)));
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
    // strips and corner crops at the displayed resolution so it picks the largest one that fits.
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
    pictures.set(key, picture);
    return picture;
}

function scaleCursorImage(source: CursorImage, width: number, height: number): CursorImage {
    if (width === source.width && height === source.height) return source;
    const hotX = Math.min(width - 1, Math.round(source.hotX * width / source.width));
    const hotY = Math.min(height - 1, Math.round(source.hotY * height / source.height));
    const pixels = new Uint8ClampedArray(width * height * 4);
    // Nearest neighbour, anchored on the click pixel even when shrinking a fractional number of pixels.
    for (let y = 0; y < height; y++) {
        const sy = Math.max(0, Math.min(source.height - 1, source.hotY + Math.floor((y - hotY) * source.height / height)));
        for (let x = 0; x < width; x++) {
            const sx = Math.max(0, Math.min(source.width - 1, source.hotX + Math.floor((x - hotX) * source.width / width)));
            const i = (sy * source.width + sx) * 4;
            pixels.set(source.pixels.subarray(i, i + 4), (y * width + x) * 4);
        }
    }
    return { url: cursorImageUrl(pixels, width, height), pixels, width, height, hotX, hotY };
}

function nativeCss(png: string, width: number, height: number, hotX: number, hotY: number, density: number): string {
    if (density === 1) return `url(${png}) ${hotX} ${hotY}`;
    const x = Math.round(hotX / density);
    const y = Math.round(hotY / density);
    if (width > 256 || height > 256 || (Math.round(x * density) === hotX && Math.round(y * density) === hotY)) {
        return `image-set(url(${png}) ${density}x) ${x} ${y}`;
    }
    // CSS hotspots use whole DIP. A .cur stores the hotspot in the bitmap's own pixels.
    // Pad the 22-byte directory to a multiple of three so the base64 PNG can be appended directly.
    const data = png.slice(png.indexOf(',') + 1);
    const header = new Uint8Array(24);
    const view = new DataView(header.buffer);
    view.setUint16(2, 2, true);
    view.setUint16(4, 1, true);
    header[6] = width;
    header[7] = height;
    view.setUint16(10, hotX, true);
    view.setUint16(12, hotY, true);
    const padding = data.endsWith('==') ? 2 : data.endsWith('=') ? 1 : 0;
    view.setUint32(14, data.length * 3 / 4 - padding, true);
    view.setUint32(18, header.length, true);
    const cur = 'data:image/x-icon;base64,' + btoa(String.fromCharCode(...header)) + data;
    return `image-set(url(${cur}) ${density}x)`;
}

function trackLargeCursor(surface: HTMLElement): LargeCursor {
    const state: LargeCursor = { picture: null, x: -1, y: -1, region: '' };
    largeCursors.set(surface, state);
    const refresh = () => updateLargeCursor(surface, state);
    const move = (e: PointerEvent) => {
        if (e.pointerType === 'touch') return;
        state.x = e.clientX;
        state.y = e.clientY;
        if (state.picture) refresh();
    };
    surface.addEventListener('pointerenter', move);
    surface.addEventListener('pointermove', move);
    surface.addEventListener('pointerleave', () => {
        state.x = state.y = -1;
        refresh();
    });
    if (surface === surface.ownerDocument.documentElement) {
        const win = surface.ownerDocument.defaultView!;
        const view = win.visualViewport;
        let pixels = pixelsPerCssPixel(win);
        let left = view?.offsetLeft ?? 0;
        let top = view?.offsetTop ?? 0;
        const viewportChanged = () => {
            const nextPixels = pixelsPerCssPixel(win);
            const nextLeft = view?.offsetLeft ?? 0;
            const nextTop = view?.offsetTop ?? 0;
            if (state.x >= 0) {
                state.x = (state.x - left) * pixels / nextPixels + nextLeft;
                state.y = (state.y - top) * pixels / nextPixels + nextTop;
            }
            pixels = nextPixels;
            left = nextLeft;
            top = nextTop;
            refresh();
        };
        win.addEventListener('resize', viewportChanged);
        view?.addEventListener('resize', viewportChanged);
        view?.addEventListener('scroll', viewportChanged);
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
    const css = nativeCss(cropCanvas.toDataURL('image/png'), right - left, bottom - top,
        pic.image.hotX - left, pic.image.hotY - top, pic.density);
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

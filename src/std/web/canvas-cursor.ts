// Copied by rs-lazarus from its std/src/web/canvas-cursor.ts into the Old School RuneScape (rev
// 229) client (built 2025-02-11), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Cursor, CursorImage } from '../java/awt/Cursor';
import { cursorDisplayScale, pixelsPerCssPixel, watchCursorDisplay } from './cursor-scale';

interface Picture {
    image: CursorImage;
    density: number;
    pixels: ImageData;
    crops: Map<string, string>;
    full: string;
    limit: number;
    interior?: string;
    fallback?: string;
}

interface PointerCursor {
    picture: Picture | null;
    x: number;
    y: number;
    /** Bitmap pixels per CSS pixel at the current display density and browser zoom. */
    units: number;
    left: number;
    top: number;
    width: number;
    height: number;
    region: string;
    stop(): void;
}

const pictures = new Map<string, Picture>();
const pointerCursors = new WeakMap<HTMLElement, PointerCursor>();
type Size = { readonly width: number; readonly height: number };
interface Display {
    image: CursorImage | null;
    size: Size;
    surface: HTMLElement;
    box?: Size & { screenPixels: number; density: number };
    stop: () => void;
}
const active = new WeakMap<HTMLCanvasElement, Display>();
const hosted = new WeakSet<HTMLCanvasElement>();
// Chromium's limit for a web cursor candidate is 128 device-independent pixels.
const MAX_NATIVE_SIZE = 128;

/** The standalone applet extends its hardware cursor to the page margins. */
function cursorSurface(canvas: HTMLCanvasElement): HTMLElement {
    return canvas.hasAttribute('data-page-cursor') ? canvas.ownerDocument.documentElement : canvas;
}

/** Remember the pointer before the first AWT hover and retain display measurements across default/custom switches. */
export function trackCanvasCursor(canvas: HTMLCanvasElement): void {
    hosted.add(canvas);
    const surface = cursorSurface(canvas);
    if (!pointerCursors.has(surface)) trackCursor(surface);
}

/** Uses the active AWT sprite in the standalone game's margins as well as on the game. */
export function applyCanvasCursor(canvas: HTMLCanvasElement, cursor: Cursor | null, size: Size = canvas): void {
    const surface = cursorSurface(canvas);
    const image = cursor?.$image;
    let current = active.get(canvas);
    if (!image) {
        if (current) {
            current.image = null;
            if (!hosted.has(canvas)) {
                current.stop();
                active.delete(canvas);
            }
        }
        const tracked = pointerCursors.get(surface);
        if (tracked) {
            tracked.picture = null;
            if (surface === canvas && !hosted.has(canvas)) {
                tracked.stop();
                pointerCursors.delete(surface);
            }
        }
        if (surface !== canvas && surface.style.cursor) surface.style.cursor = '';
        const css = cursor?.$css ?? '';
        if (canvas.style.cursor !== css) canvas.style.cursor = css;
        return;
    }
    if (surface !== canvas && canvas.style.cursor) canvas.style.cursor = '';
    if (current) {
        current.image = image;
        current.size = size;
        current.surface = surface;
    } else {
        const stop = watchCursorDisplay(canvas, () => refreshCanvasCursor(canvas));
        current = { image, size, surface, stop };
        active.set(canvas, current);
    }
    showCursor(canvas, current);
}

/** AWT size, ResizeObserver and zoom notifications invalidate geometry, even while the default cursor is active. */
export function refreshCanvasCursor(canvas: HTMLCanvasElement): void {
    const current = active.get(canvas);
    if (!current) return;
    current.box = undefined;
    if (current.image) showCursor(canvas, current);
}

/** Measures the display once per resize; changing the Java cursor does not change the canvas box. */
function showCursor(canvas: HTMLCanvasElement, current: Display): void {
    const { image, size, surface } = current;
    if (!image || !size.width || !size.height) return;
    if (!current.box) {
        const { width, height } = canvas.getBoundingClientRect();
        if (!width || !height) return;
        current.box = { width, height, ...cursorDisplayScale(canvas) };
    }
    const { width, height, screenPixels, density } = current.box;
    const scale = Math.min(width / size.width, height / size.height) * screenPixels;
    const picture = nativePicture(image, scale, density);
    const tracked = pointerCursors.get(surface) ?? trackCursor(surface);
    const units = screenPixels * picture.density / density;
    if (tracked.picture === picture && tracked.units === units) return;
    tracked.picture = picture;
    tracked.units = units;
    tracked.region = '';
    updateCursorRegion(surface, tracked);
}

/** Native AWT cursor bitmap at this canvas magnification and screen density. */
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
        image, density,
        pixels: new ImageData(new Uint8ClampedArray(image.pixels), width, height), crops: new Map(),
        full, limit,
    };
    // AWT can create a fresh object for the same cursor whenever the hovered action changes.
    if (pictures.size >= 16) pictures.delete(pictures.keys().next().value!);
    pictures.set(key, picture);
    return picture;
}

/** Nearest-neighbour magnification of the AWT pixels around the original click hotspot. */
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
            const out = (y * width + x) * 4;
            pixels[out] = source.pixels[i];
            pixels[out + 1] = source.pixels[i + 1];
            pixels[out + 2] = source.pixels[i + 2];
            pixels[out + 3] = source.pixels[i + 3];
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

/** Tracks the page pointer for AWT's native cursor, including viewport changes with a stationary mouse. */
function trackCursor(surface: HTMLElement): PointerCursor {
    const doc = surface.ownerDocument;
    const win = doc.defaultView!, view = win.visualViewport;
    let pixels = pixelsPerCssPixel(win);
    const state: PointerCursor = {
        picture: null, x: -1, y: -1, region: '', units: 1, stop,
        left: view?.offsetLeft ?? 0, top: view?.offsetTop ?? 0,
        width: view?.width ?? doc.documentElement.clientWidth, height: view?.height ?? doc.documentElement.clientHeight,
    };
    pointerCursors.set(surface, state);
    const move = (e: PointerEvent) => {
        if (e.pointerType === 'touch') return;
        state.x = e.clientX;
        state.y = e.clientY;
        if (state.picture) updateCursorRegion(surface, state);
    };
    const leave = () => { state.x = state.y = -1; };
    const viewportChanged = () => {
        const nextPixels = pixelsPerCssPixel(win);
        const left = view?.offsetLeft ?? 0, top = view?.offsetTop ?? 0;
        if (state.x >= 0) {
            state.x = (state.x - state.left) * pixels / nextPixels + left;
            state.y = (state.y - state.top) * pixels / nextPixels + top;
        }
        pixels = nextPixels;
        state.left = left;
        state.top = top;
        state.width = view?.width ?? doc.documentElement.clientWidth;
        state.height = view?.height ?? doc.documentElement.clientHeight;
        if (state.picture) updateCursorRegion(surface, state);
    };
    surface.addEventListener('pointerenter', move);
    surface.addEventListener('pointermove', move);
    surface.addEventListener('pointerleave', leave);
    win.addEventListener('resize', viewportChanged);
    view?.addEventListener('resize', viewportChanged);
    view?.addEventListener('scroll', viewportChanged);
    function stop(): void {
        surface.removeEventListener('pointerenter', move);
        surface.removeEventListener('pointermove', move);
        surface.removeEventListener('pointerleave', leave);
        win.removeEventListener('resize', viewportChanged);
        view?.removeEventListener('resize', viewportChanged);
        view?.removeEventListener('scroll', viewportChanged);
    }
    return state;
}

/** Shows the full native sprite first, then only crops that can fit at this pointer position. */
function updateCursorRegion(surface: HTMLElement, state: PointerCursor): void {
    const pic = state.picture;
    if (!pic) return;
    const { width, height, hotX, hotY } = pic.image;
    let left = 0, top = 0, right = width, bottom = height;
    if (state.x >= 0 && state.y >= 0) {
        const x = state.x - state.left, y = state.y - state.top, units = state.units;
        left = Math.max(0, hotX - Math.max(0, Math.floor(x * units)));
        top = Math.max(0, hotY - Math.max(0, Math.floor(y * units)));
        right = Math.min(width, hotX + Math.max(1, Math.floor((state.width - x) * units)));
        bottom = Math.min(height, hotY + Math.max(1, Math.floor((state.height - y) * units)));
    }
    // Oversized AWT images still get the largest legal bitmap containing the original tip.
    if (right - left > pic.limit) {
        left = Math.max(left, Math.min(right - pic.limit, hotX - (pic.limit >> 1)));
        right = left + pic.limit;
    }
    if (bottom - top > pic.limit) {
        top = Math.max(top, Math.min(bottom - pic.limit, hotY - (pic.limit >> 1)));
        bottom = top + pic.limit;
    }
    if (!left && !top && right === width && bottom === height) {
        if (state.region === 'full') return;
        pic.interior ??= pic.full + ', ' + fallbackCss(pic);
        surface.style.cursor = pic.interior;
        state.region = 'full';
        return;
    }
    const key = `${left},${top},${right},${bottom}`;
    if (key === state.region) return;
    state.region = key;
    const options = new Set([pic.full, cropCss(pic, left, top, right, bottom)]);
    // CSS pointer coordinates can be rounded. The final edge crop also fits if the mouse reaches
    // the boundary between events. All candidates keep the same bitmap pixel under the mouse.
    options.add(cropCss(pic, left ? Math.min(hotX, left + 1) : 0, top ? Math.min(hotY, top + 1) : 0,
        right < width ? Math.max(hotX + 1, right - 1) : width, bottom < height ? Math.max(hotY + 1, bottom - 1) : height));
    options.add(cropCss(pic, left ? hotX : 0, top ? hotY : 0,
        right < width ? hotX + 1 : width, bottom < height ? hotY + 1 : height));
    options.add(fallbackCss(pic));
    surface.style.cursor = [...options].join(', ');
}

/** A native fallback for pointer travel between events, including Chromium's 32-DIP cursor allowance. */
function fallbackCss(pic: Picture): string {
    if (pic.fallback) return pic.fallback;
    const { width, height, hotX, hotY } = pic.image;
    const tip = cropCss(pic, hotX, hotY, hotX + 1, hotY + 1) + ', auto';
    const allowance = Math.max(1, Math.floor(32 * pic.density));
    if (width <= allowance && height <= allowance) return pic.fallback = tip;
    const w = Math.min(width, allowance), h = Math.min(height, allowance);
    const l = Math.max(0, Math.min(width - w, hotX - (w >> 1)));
    const t = Math.max(0, Math.min(height - h, hotY - (h >> 1)));
    return pic.fallback = cropCss(pic, l, t, l + w, t + h) + ', ' + tip;
}

const cropCanvases = new WeakMap<Document, HTMLCanvasElement>();

/** Encodes the visible rectangle as a native cursor with its hotspot relative to the cropped bitmap. */
function cropCss(pic: Picture, left: number, top: number, right: number, bottom: number): string {
    if (!left && !top && right === pic.image.width && bottom === pic.image.height) return pic.full;
    const key = `${left},${top},${right},${bottom}`;
    const cached = pic.crops.get(key);
    if (cached !== undefined) return cached;
    let cropCanvas = cropCanvases.get(document);
    if (!cropCanvas) {
        cropCanvas = document.createElement('canvas');
        cropCanvases.set(document, cropCanvas);
    }
    if (cropCanvas.width !== right - left) cropCanvas.width = right - left;
    if (cropCanvas.height !== bottom - top) cropCanvas.height = bottom - top;
    cropCanvas.getContext('2d', { willReadFrequently: true })?.putImageData(pic.pixels, -left, -top);
    const css = nativeCss(cropCanvas.toDataURL('image/png'), right - left, bottom - top,
        pic.image.hotX - left, pic.image.hotY - top, pic.density);
    if (pic.crops.size >= 48) pic.crops.delete(pic.crops.keys().next().value!);
    pic.crops.set(key, css);
    return css;
}

const cursorUrls: { width: number; height: number; pixels: Uint8ClampedArray; url: string }[] = [];

/** Exact equality also catches a Java caller changing the contents of a previously used pixel array. */
function samePixels(a: Uint8ClampedArray, b: Uint8ClampedArray): boolean {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
}

/** Reuses the PNG when AWT recreates a previously shown cursor sprite, including images sent from a client worker. */
export function cursorImageUrl(rgba: Uint8ClampedArray, w: number, h: number): string {
    for (let i = 0; i < cursorUrls.length; i++) {
        const entry = cursorUrls[i];
        if (entry.width !== w || entry.height !== h || !samePixels(rgba, entry.pixels)) continue;
        if (i) { cursorUrls.splice(i, 1); cursorUrls.unshift(entry); }
        return entry.url;
    }
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    if (ctx === null) return '';
    const pixels = new Uint8ClampedArray(rgba);
    ctx.putImageData(new ImageData(pixels, w, h), 0, 0);
    const url = canvas.toDataURL('image/png');
    if (w <= 256 && h <= 256) {
        if (cursorUrls.length >= 16) cursorUrls.pop();
        cursorUrls.unshift({ width: w, height: h, pixels, url });
    }
    return url;
}

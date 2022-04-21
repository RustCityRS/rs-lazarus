// Copied by rs-lazarus from its std/src/java/awt/Toolkit.ts into the Old School RuneScape (rev 204)
// client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Cursor, type CursorImage } from './Cursor';
import { Clipboard } from './datatransfer/Clipboard';
import { EventQueue } from './EventQueue';
import { Image } from './Image';
import { BufferedImage } from './image/BufferedImage';
import { fourComponentJpegSize } from './jpeg';
import type { Point } from './Point';
import { cursorImageUrl } from '../../web/canvas-cursor';
import { ImageFormat, ImageDecodeError, ImageWasm, isPng, type WasmImage } from '../../natives/image';

// java.awt.Toolkit
export class Toolkit {
    private static readonly instance = new Toolkit();
    private readonly eventQueue = new EventQueue();
    private systemClipboard: Clipboard | null = null;

    // java.awt.Toolkit.getDefaultToolkit()Ljava/awt/Toolkit;
    static getDefaultToolkit(): Toolkit {
        return Toolkit.instance;
    }

    // java.awt.Toolkit.getSystemClipboard()Ljava/awt/datatransfer/Clipboard;
    getSystemClipboard(): Clipboard {
        if (this.systemClipboard === null) {
            this.systemClipboard = new Clipboard('System');
        }
        return this.systemClipboard;
    }

    // java.awt.Toolkit.getSystemEventQueue()Ljava/awt/EventQueue;
    getSystemEventQueue(): EventQueue {
        return this.eventQueue;
    }

    // java.awt.Toolkit.createCustomCursor(Ljava/awt/Image;Ljava/awt/Point;Ljava/lang/String;)Ljava/awt/Cursor;
    createCustomCursor(cursor: Image | null, hotSpot: Point | null, name: string | null): Cursor {
        const image = customCursorImage(cursor, hotSpot);
        if (image === 'none') {
            return new Cursor(name, 'none');
        }
        if (image === null) {
            return new Cursor(name);
        }
        return new Cursor(name, `url(${image.url}) ${image.hotX} ${image.hotY}, auto`, image);
    }

    // java.awt.Toolkit.createImage([B)Ljava/awt/Image;
    createImage(data: Int8Array | null): Image {
        const img = new Image();
        img.width = img.height = -1;
        if (!data) {
            img.decodeFailed = true;
            return img;
        }
        const bytes = new Uint8Array(data.buffer, data.byteOffset, data.length);
        // AWT reports the dimensions even when it cannot convert the JPEG. Clients use
        // MediaTracker's error to select the indexed loading sprites, including their padding.
        const unsupported = fourComponentJpegSize(bytes);
        if (unsupported) {
            img.width = unsupported.width;
            img.height = unsupported.height;
            img.decodeFailed = true;
            return img;
        }
        const wasm = typeof ImageData === 'undefined' ? null : decodeWithWasm(bytes);
        if (wasm !== null) {
            const idata = new ImageData(new Uint8ClampedArray(wasm.data.buffer), wasm.width, wasm.height);
            img.width = wasm.width;
            img.height = wasm.height;
            img.imageData = idata;
            img.rgbaBytes = idata.data;
            return img;
        }
        if (typeof Blob === 'undefined' || typeof createImageBitmap === 'undefined') {
            img.decodeFailed = true;
            return img;
        }
        const blob = new Blob([bytes.slice()]);
        img.decodePromise = (async () => {
            const bitmap = await createImageBitmap(blob);
            try {
                img.width = bitmap.width;
                img.height = bitmap.height;
                const off = typeof OffscreenCanvas !== 'undefined'
                    ? new OffscreenCanvas(bitmap.width, bitmap.height) : document.createElement('canvas');
                off.width = bitmap.width;
                off.height = bitmap.height;
                const ctx = off.getContext('2d') as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
                if (!ctx) {
                    img.decodeFailed = true;
                    return;
                }
                ctx.drawImage(bitmap, 0, 0);
                const idata = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
                img.imageData = idata;
                img.rgbaBytes = idata.data;
            } finally {
                bitmap.close();
            }
        })().catch(() => {
            img.decodeFailed = true;
        });
        return img;
    }
}

/** A PNG or JPEG file as RGBA, or null to leave it to the other decoders (also when the module is not loaded). */
function decodeWithWasm(bytes: Uint8Array): WasmImage | null {
    if (!ImageWasm.isLoaded()) return null;
    const format = isPng(bytes) ? ImageFormat.Png : bytes[0] === 0xff && bytes[1] === 0xd8 ? ImageFormat.Jpeg : null;
    if (format === null) return null;
    try {
        return ImageWasm.decode(bytes, format, true);
    } catch (error) {
        if (error instanceof ImageDecodeError) return null;
        throw error;
    }
}

/**
 * A custom cursor's picture: the image as a PNG data URL with its hotspot, or `none` for a fully
 * transparent image (how the client hides the cursor). Null, the default cursor, when the image
 * has no pixels the runtime can read.
 *
 * Trim transparent margins while retaining the hotspot so the native bitmap fits closer to an edge.
 */
function customCursorImage(image: Image | null, hotSpot: Point | null): CursorImage | 'none' | null {
    if (!(image instanceof BufferedImage)) return null;
    const argb = image.$argbPixels();
    const width = image.width | 0;
    const height = image.height | 0;
    if (argb === null || width <= 0 || height <= 0) return null;
    const hotX = Math.min(Math.max(hotSpot?.x ?? 0, 0), width - 1);
    const hotY = Math.min(Math.max(hotSpot?.y ?? 0, 0), height - 1);

    let left = hotX;
    let top = hotY;
    let right = hotX;
    let bottom = hotY;
    let visible = false;
    for (let y = 0; y < height; y++) {
        for (let x = 0; x < width; x++) {
            if (argb[y * width + x] >>> 24 === 0) continue;
            visible = true;
            if (x < left) left = x;
            if (x > right) right = x;
            if (y < top) top = y;
            if (y > bottom) bottom = y;
        }
    }
    if (!visible) return 'none';

    const w = right - left + 1;
    const h = bottom - top + 1;
    const rgba = new Uint8ClampedArray(w * h * 4);
    for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
            const p = argb[(top + y) * width + left + x];
            const o = (y * w + x) * 4;
            rgba[o] = (p >>> 16) & 0xff;
            rgba[o + 1] = (p >>> 8) & 0xff;
            rgba[o + 2] = p & 0xff;
            rgba[o + 3] = p >>> 24;
        }
    }
    const picture = { pixels: rgba, width: w, height: h, hotX: hotX - left, hotY: hotY - top };
    // In a worker there is no toDataURL: the page makes the picture from the pixels (`cursorImageUrl`).
    if (typeof document === 'undefined') return { url: '', ...picture };
    return { url: cursorImageUrl(rgba, w, h), ...picture };
}


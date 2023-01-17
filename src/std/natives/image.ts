// Copied by rs-lazarus from its std/src/natives/image.ts into the Old School RuneScape (rev 211)
// client (built 2023-01-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { wasmBytes } from '../jvm/wasmAsset';

interface ImageExports {
    memory: WebAssembly.Memory;
    input(length: number): number;
    output(): number;
    width(): number;
    height(): number;
    components(): number;
    jpeg_error(): number;
    decode_png(length: number, rgba: number): number;
    decode_jpeg(length: number, rgba: number): number;
}

export interface WasmImage {
    readonly width: number;
    readonly height: number;
    /** PNG channels or JPEG components. */
    readonly components: number;
    /** Straight RGBA bytes, or little-endian ARGB ints (BufferedImage.setRGB), row by row. */
    readonly data: Uint8Array<ArrayBuffer>;
}

const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];

/** PNG section 5.2: the file starts with the PNG signature. */
export const enum ImageFormat {
    Png,
    Jpeg,
}

export function isPng(bytes: Uint8Array): boolean {
    return bytes.length >= 8 && PNG_SIGNATURE.every((value, i) => bytes[i] === value);
}

/** An image the decoder rejects; ImageIO reports it as an IOException. */
export class ImageDecodeError extends Error {
}

const ERRORS: Readonly<Record<number, string>> = {
    [-1]: 'Not enough memory for the image',
    [-2]: 'Invalid PNG header',
    [-3]: 'Invalid PNG image format',
    [-4]: 'Truncated PNG chunk',
    [-5]: 'Invalid PNG compressed data',
    [-6]: 'Invalid PNG scanline length',
    [-7]: 'Invalid PNG scanline filter',
    [-8]: 'Invalid PNG palette index',
    [-20]: 'Unsupported JPEG component count',
    [-21]: 'Unsupported Image Type',
};

/**
 * `image-decode.wasm` (std/csrc/image-decode): PNG over zlib and JPEG with the Independent JPEG
 * Group's libjpeg 6b, decoded without waiting so ImageIO.read and Toolkit.createImage stay
 * synchronous. Loaded before the client boots; until then callers use the TypeScript decoders.
 */
export class ImageWasm {
    private static module: WebAssembly.Module | null = null;
    private static kernel: ImageExports | null = null;

    static isLoaded(): boolean {
        return this.kernel !== null;
    }

    static async load(url = '/wasm/image-decode.wasm'): Promise<boolean> {
        if (this.kernel !== null) {
            return true;
        }
        if (typeof WebAssembly === 'undefined') {
            return false;
        }
        try {
            const bytes = await wasmBytes(url);
            if (bytes === null) {
                return false;
            }
            this.installModule(await WebAssembly.compile(bytes));
            return true;
        } catch {
            return false;
        }
    }

    static installModule(module: WebAssembly.Module): void {
        this.module = module;
        this.kernel = new WebAssembly.Instance(module).exports as unknown as ImageExports;
    }

    /** Decodes a whole PNG (signature already checked) or JPEG file. Throws ImageDecodeError. */
    static decode(bytes: Uint8Array, format: ImageFormat, rgba: boolean): WasmImage {
        const kernel = this.kernel;
        if (kernel === null) {
            throw new ImageDecodeError('image-decode.wasm is not loaded');
        }
        const at = kernel.input(bytes.length);
        if (at === 0) {
            throw new ImageDecodeError(ERRORS[-1]);
        }
        new Uint8Array(kernel.memory.buffer, at, bytes.length).set(bytes);
        let status: number;
        try {
            status = format === ImageFormat.Png ? kernel.decode_png(bytes.length, rgba ? 1 : 0) : kernel.decode_jpeg(bytes.length, rgba ? 1 : 0);
        } catch (error) {
            if (!(error instanceof WebAssembly.RuntimeError)) {
                throw error;
            }
            // libjpeg's errors trap, which leaves the shadow stack pointer where the trap was.
            const code = kernel.jpeg_error();
            this.installModule(this.module!);
            throw new ImageDecodeError(`Corrupt or unsupported JPEG data (libjpeg error ${code})`);
        }
        if (status < 0) {
            throw new ImageDecodeError(ERRORS[status] ?? `Image decoding failed (${status})`);
        }
        const width = kernel.width();
        const height = kernel.height();
        const data = new Uint8Array(kernel.memory.buffer, kernel.output(), width * height * 4).slice();
        return { width, height, components: kernel.components(), data };
    }
}

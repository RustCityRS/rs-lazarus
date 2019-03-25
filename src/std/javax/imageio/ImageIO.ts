// Copied by rs-lazarus from its std/src/javax/imageio/ImageIO.ts into the Old School RuneScape (rev
// 179) client (built 2019-03-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { BufferedImage } from '../../java/awt/image/BufferedImage';
import { decodeJpeg } from '../../java/awt/jpeg';
import { ByteArrayInputStream } from '../../java/io/ByteArrayInputStream';
import type { InputStream } from '../../java/io/InputStream';
import { IOException } from '../../java/io/IOException';
import { requireNonNull } from '../../jvm';
import { ImageFormat, ImageDecodeError, ImageWasm, isPng } from '../../natives/image';
import { readPng } from './png';

// The sprite decoder reads a grayscale raster as samples and a grayscale/alpha raster as pairs.
// Selects the BufferedImage type Java ImageIO uses for color, grayscale and grayscale/alpha PNGs.
function pngType(bytes: Uint8Array): number {
    if (bytes[25] === 0) return 10;
    if (bytes[25] === 4) return 0;
    return 2;
}

interface Decoded {
    readonly width: number;
    readonly height: number;
    readonly components: number;
    /** ARGB, row by row. */
    readonly pixels: Int32Array;
}

/** image-decode.wasm: zlib and the Independent JPEG Group's libjpeg 6b, which Java's reader uses. */
function viaWasm(bytes: Uint8Array, format: ImageFormat): Decoded {
    try {
        const image = ImageWasm.decode(bytes, format, false);
        return { ...image, pixels: new Int32Array(image.data.buffer) };
    } catch (error) {
        if (error instanceof ImageDecodeError) throw new IOException(error.message);
        throw error;
    }
}

/** The TypeScript decoders, the same pixels, until the module has loaded. */
function viaTypeScript(bytes: Uint8Array, format: ImageFormat): Decoded {
    if (format === ImageFormat.Png) return { ...readPng(bytes)!, components: 0 };
    let jpeg;
    try {
        jpeg = decodeJpeg(bytes);
    } catch (error) {
        throw new IOException(error instanceof Error ? error.message : String(error));
    }
    const rgba = jpeg.rgba;
    const pixels = new Int32Array(jpeg.width * jpeg.height);
    for (let i = 0, k = 0; i < pixels.length; i++, k += 4) {
        pixels[i] = (rgba[k + 3] << 24) | (rgba[k] << 16) | (rgba[k + 1] << 8) | rgba[k + 2];
    }
    return { width: jpeg.width, height: jpeg.height, components: jpeg.components, pixels };
}

// javax.imageio.ImageIO
//
// Synchronous, and so not among lazarus-hierarchy's blocking JDK calls: an awaited read would make
// every caller async, and 742 decodes textures and sprites from inside its draw calls.
export class ImageIO {
    private static useCache = true;

    // javax.imageio.ImageIO.setUseCache(Z)V
    static setUseCache(useCache: boolean): void {
        this.useCache = useCache;
    }

    // javax.imageio.ImageIO.getUseCache()Z
    static getUseCache(): boolean {
        return this.useCache;
    }

    // javax.imageio.ImageIO.read(Ljava/io/InputStream;)Ljava/awt/image/BufferedImage;
    // Only a byte array can be read without waiting; the clients' callers pass a ByteArrayInputStream.
    static read(stream: InputStream | null): BufferedImage | null {
        const input = requireNonNull(stream);
        if (!(input instanceof ByteArrayInputStream)) {
            throw new IOException('ImageIO.read reads only a ByteArrayInputStream synchronously');
        }
        const bytes = input.readAllRemainingSync();
        if (!bytes.length) {
            return null;
        }
        const format = isPng(bytes) ? ImageFormat.Png : bytes[0] === 0xff && bytes[1] === 0xd8 ? ImageFormat.Jpeg : null;
        if (format === null) {
            // Java also has GIF and BMP readers; no client reads those through ImageIO.
            if ((bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46) || (bytes[0] === 0x42 && bytes[1] === 0x4d)) {
                throw new IOException('ImageIO.read: GIF and BMP decoding is not implemented');
            }
            return null; // no reader for this format
        }
        const image = ImageWasm.isLoaded() ? viaWasm(bytes, format) : viaTypeScript(bytes, format);
        const type = format === ImageFormat.Png ? pngType(bytes) : image.components === 1 ? 10 : 1;
        const result = new BufferedImage(image.width, image.height, type);
        result.setRGB(0, 0, image.width, image.height, image.pixels, 0, image.width);
        return result;
    }
}

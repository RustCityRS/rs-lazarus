// Copied by rs-lazarus from its std/src/java/awt/image/BufferedImage.ts into the Old School
// RuneScape (rev 174) client (built 2018-08-23), decompiled to TypeScript on 2026-12-25. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { flushKept, refreshKept } from '../../../jvm/kept-arrays';
import { ArrayIndexOutOfBoundsException } from '../../lang/ArrayIndexOutOfBoundsException';
import type { Hashtable } from '../../util/Hashtable';
import { Image } from '../Image';
import { ColorModel } from './ColorModel';
import { DataBufferInt } from './DataBufferInt';
import { DirectColorModel } from './DirectColorModel';
import { Raster } from './Raster';
import { SampleModel } from './SampleModel';

const LITTLE_ENDIAN = new Uint8Array(Uint32Array.of(1).buffer)[0] === 1;
const IMAGE_WORDS = new WeakMap<ImageData, Uint32Array>();

function getImageWords(data: ImageData): Uint32Array {
    let words = IMAGE_WORDS.get(data);
    if (!words) {
        words = new Uint32Array(data.data.buffer, data.data.byteOffset, data.data.length >>> 2);
        IMAGE_WORDS.set(data, words);
    }
    return words;
}

function isStandardOpaqueRgbModel(model: ColorModel | null): boolean {
    if (model === null) return true;
    return (
        model instanceof DirectColorModel &&
        model.getRGB === DirectColorModel.prototype.getRGB &&
        model.rmask === 0xff0000 &&
        model.gmask === 0xff00 &&
        model.bmask === 0xff
    );
}

const TYPE_INT_ARGB = 2;
const TYPE_INT_ARGB_PRE = 3;

// java.awt.image.BufferedImage
export class BufferedImage extends Image {
    private readonly rasterData: Int32Array | null;
    private readonly cmodel: ColorModel | null;
    /** The BufferedImage.TYPE_* it was made with, or 0 (TYPE_CUSTOM) for one built on a raster. */
    private readonly imageType: number;

    private raster: Raster | null = null;

    // java.awt.image.BufferedImage.<init>(III)V
    constructor(width: number, height: number, imageType: number);
    // java.awt.image.BufferedImage.<init>(Ljava/awt/image/ColorModel;Ljava/awt/image/WritableRaster;ZLjava/util/Hashtable;)V
    constructor(
        cmodel: ColorModel | null,
        raster: Raster | null,
        isRasterPremultiplied?: boolean,
        properties?: Hashtable | null,
    );
    // Implements the java.awt.image.BufferedImage.<init> overloads above.
    constructor(
        first: ColorModel | number | null,
        second: Raster | number | null,
        _third?: boolean | number,
        _fourth?: Hashtable | null,
    ) {
        super();
        if (typeof first === 'number') {
            this.width = Math.max(1, first | 0);
            this.height = Math.max(1, (typeof second === 'number' ? second : 1) | 0);
            this.rasterData = new Int32Array(this.width * this.height);
            this.cmodel = new DirectColorModel(32, 0xff0000, 0xff00, 0xff);
            this.imageType = typeof _third === 'number' ? _third | 0 : 0;
        } else {
            this.cmodel = first;
            const raster = second instanceof Raster ? second : null;
            this.raster = raster;
            this.width = raster?.sampleModel?.width ?? 0;
            this.height = raster?.sampleModel?.height ?? 0;
            this.rasterData =
                raster?.dataBuffer instanceof DataBufferInt ? raster.dataBuffer.data : null;
            this.imageType = 0;
        }
    }

    // java.awt.image.BufferedImage.getType()I
    getType(): number {
        return this.imageType;
    }

    // java.awt.image.BufferedImage.getRaster()Ljava/awt/image/WritableRaster;
    getRaster(): Raster {
        const bands = this.imageType === 10 ? 1 : this.imageType === 0 ? 2
            : this.imageType === TYPE_INT_ARGB || this.imageType === TYPE_INT_ARGB_PRE ? 4 : 3;
        return this.raster ??= new Raster(new SampleModel(this.width, this.height), new DataBufferInt(this.rasterData), bands);
    }

    // java.awt.image.BufferedImage.getData()Ljava/awt/image/Raster;
    getData(): Raster {
        return this.getRaster().copy();
    }

    // java.awt.image.BufferedImage.getRGB(IIII[III)[I
    getRGB(x: number, y: number, width: number, height: number, dest: Int32Array | null, offset: number, stride: number): Int32Array {
        const out = dest ?? new Int32Array(offset + height * stride);
        if (width <= 0 || height <= 0) {
            return out;
        }
        const pixels = this.rasterData;
        if (pixels === null || x < 0 || y < 0 || x + width > this.width || y + height > this.height) {
            throw new ArrayIndexOutOfBoundsException();
        }
        refreshKept(pixels, y * this.width + x, (y + height - 1) * this.width + x + width);
        const argb = this.imageType === TYPE_INT_ARGB || this.imageType === TYPE_INT_ARGB_PRE;
        const opaqueRgb = isStandardOpaqueRgbModel(this.cmodel);
        for (let row = 0; row < height; row++) {
            const at = (y + row) * this.width + x;
            const dst = offset + row * stride;
            if (dst < 0 || dst + width > out.length) {
                throw new ArrayIndexOutOfBoundsException();
            }
            if (argb) {
                out.set(pixels.subarray(at, at + width), dst);
            } else if (opaqueRgb) {
                for (let col = 0; col < width; col++) {
                    out[dst + col] = pixels[at + col] | 0xff000000;
                }
            } else {
                for (let col = 0; col < width; col++) {
                    out[dst + col] = this.cmodel!.getRGB(pixels[at + col]);
                }
            }
        }
        return out;
    }

    // java.awt.image.BufferedImage.setRGB(IIII[III)V
    setRGB(
        startX: number,
        startY: number,
        w: number,
        h: number,
        rgbArray: Int32Array | null,
        offset: number,
        scansize: number,
    ): void {
        if (!rgbArray || !this.rasterData) {
            return;
        }
        // a kept raster is written back as one span: the columns around the rectangle in it are
        // brought up to date first, so they go back unchanged
        const first = (startY | 0) * this.width + (startX | 0);
        const end = first + ((h | 0) - 1) * this.width + (w | 0);
        if ((w | 0) > 0 && (h | 0) > 0) refreshKept(this.rasterData, first, end);
        for (let row = 0; row < (h | 0); row++) {
            const dstRow = ((startY | 0) + row) * this.width + (startX | 0);
            const srcRow = (offset | 0) + row * (scansize | 0);
            for (let col = 0; col < (w | 0); col++) {
                this.rasterData[dstRow + col] = rgbArray[srcRow + col];
            }
        }
        if ((w | 0) > 0 && (h | 0) > 0) flushKept(this.rasterData, first, end);
    }

    /** The full raster as ARGB words for AWT cursor images. */
    $argbPixels(): Int32Array | null {
        const raster = this.rasterData;
        if (raster === null) {
            return null;
        }
        if (this.imageType === TYPE_INT_ARGB || this.imageType === TYPE_INT_ARGB_PRE) {
            refreshKept(raster);
            return raster;
        }
        return this.getRGB(0, 0, this.width, this.height, null, 0, this.width);
    }

    // Exposes the java.awt.image.BufferedImage raster as browser ImageData.
    override readImageData(
        ctx: CanvasRenderingContext2D,
        x: number,
        y: number,
        w: number,
        h: number,
    ): ImageData | null {
        const raster = this.rasterData;
        if (raster === null || this.width <= 0 || this.height <= 0) {
            return null;
        }
        if (this.imageData === null) {
            this.imageData =
                typeof ctx.createImageData === 'function'
                    ? ctx.createImageData(this.width, this.height)
                    : new ImageData(this.width, this.height);
            this.rgbaBytes = this.imageData.data;
        }
        const target = this.imageData;
        const rgba = target.data;
        const imgW = this.width;
        if (w > 0 && h > 0) refreshKept(raster, y * imgW + x, (y + h - 1) * imgW + x + w);

        if (
            LITTLE_ENDIAN &&
            rgba.BYTES_PER_ELEMENT === 1 &&
            (rgba.byteOffset & 3) === 0 &&
            isStandardOpaqueRgbModel(this.cmodel)
        ) {
            const words = getImageWords(target);
            for (let row = y; row < y + h; row++) {
                const start = row * imgW + x;
                const end = start + w;
                for (let pos = start; pos < end; pos++) {
                    const rgb = raster[pos];
                    words[pos] =
                        0xff000000 | ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >>> 16) & 0xff);
                }
            }
            return target;
        }

        const model = this.cmodel ?? new ColorModel();
        for (let row = y; row < y + h; row++) {
            let pos = row * imgW + x;
            let index = pos * 4;
            for (let col = 0; col < w; col++) {
                const argb = model.getRGB(raster[pos++]);
                rgba[index] = (argb >>> 16) & 0xff;
                rgba[index + 1] = (argb >>> 8) & 0xff;
                rgba[index + 2] = argb & 0xff;
                rgba[index + 3] = (argb >>> 24) & 0xff;
                index += 4;
            }
        }
        return target;
    }
}

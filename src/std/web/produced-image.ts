// Copied by rs-lazarus from its std/src/web/produced-image.ts into the Old School RuneScape (rev
// 231) client (built 2025-06-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../jvm';
import { Image } from '../java/awt/Image';
import { ColorModel } from '../java/awt/image/ColorModel';
import { DirectColorModel } from '../java/awt/image/DirectColorModel';
import type { ImageConsumer } from '../java/awt/image/ImageConsumer';
import type { ImageObserver } from '../java/awt/image/ImageObserver';
import type { ImageProducer } from '../java/awt/image/ImageProducer';
import type { Hashtable } from '../java/util/Hashtable';

const LITTLE_ENDIAN = new Uint8Array(Uint32Array.of(1).buffer)[0] === 1;
const IMAGE_WORDS = new WeakMap<ImageData, Uint32Array>();

const IMAGEERROR = 1;
const SINGLEFRAMEDONE = 2;
const STATICIMAGEDONE = 3;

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

/** Host ToolkitImage / ImageRepresentation consumer backing Component.createImage(ImageProducer). */
export class ProducedImage extends Image implements ImageConsumer {
    private cmodel: ColorModel | null = null;
    private raster: Int32Array | null = null;
    private consuming = false;
    private allBits = false;
    private frameBits = false;
    private aborted = false;
    private error = false;

    constructor(private readonly source: ImageProducer) {
        super();
        this.width = -1;
        this.height = -1;
    }

    private startProduction(): void {
        if (!this.consuming) {
            this.consuming = true;
            this.source.startProduction(this);
        }
    }

    override prepare(_observer: ImageObserver | null): boolean {
        if (this.error) {
            return false;
        }
        if (!this.allBits) {
            this.startProduction();
        }
        return this.allBits;
    }

    override readImageData(
        ctx: CanvasRenderingContext2D,
        x: number,
        y: number,
        w: number,
        h: number,
    ): ImageData | null {
        if (this.error) {
            return null;
        }
        if (!this.allBits && !this.aborted) {
            this.startProduction();
        }
        if ((!this.allBits && !this.frameBits) || this.raster === null) {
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
        const raster = this.raster;
        const imgW = this.width;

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

    setDimensions(width: number, height: number): void {
        const w = width | 0;
        const h = height | 0;
        if (w <= 0 || h <= 0) {
            this.imageComplete(IMAGEERROR);
            return;
        }
        if (this.width !== w || this.height !== h) {
            this.raster = null;
            this.imageData = null;
            this.rgbaBytes = null;
        }
        this.width = w;
        this.height = h;
    }

    setProperties(_props: Hashtable | null): void {
    }

    setColorModel(model: ColorModel | null): void {
        if (this.cmodel === null) {
            this.cmodel = model;
        } else if (isStandardOpaqueRgbModel(model)) {
            this.cmodel = model;
        }
    }

    setHints(_hintflags: number): void {
    }

    setPixels(
        x: number,
        y: number,
        w: number,
        h: number,
        model: ColorModel | null,
        pixels: Int32Array | null,
        off: number,
        scansize: number,
    ): void {
        const src = requireNonNull(pixels);
        if (this.raster === null) {
            if (this.cmodel === null) {
                this.cmodel = model;
            }
            if (this.width <= 0 || this.height <= 0) {
                throw new RangeError(`Width (${this.width}) and height (${this.height}) must be > 0`);
            }
            this.raster = new Int32Array(this.width * this.height);
            this.imageData = null;
            this.rgbaBytes = null;
        }
        const dst = this.raster;
        const dstW = this.width;
        if (x < 0 || y < 0 || ((x + w) | 0) > dstW || ((y + h) | 0) > this.height) {
            throw new RangeError('Coordinate out of bounds!');
        }
        if (model === this.cmodel || model === null) {
            if (off === 0 && scansize === w && w === dstW && x === 0) {
                dst.set(src.subarray(0, w * h), y * dstW);
            } else {
                let lineOff = off;
                for (let row = 0; row < h; row++, lineOff = (lineOff + scansize) | 0) {
                    dst.set(src.subarray(lineOff, lineOff + w), (y + row) * dstW + x);
                }
            }
        } else {
            let lineOff = off;
            for (let row = 0; row < h; row++, lineOff = (lineOff + scansize) | 0) {
                let dstPos = (y + row) * dstW + x;
                for (let col = 0; col < w; col++) {
                    dst[dstPos++] = model.getRGB(src[lineOff + col]);
                }
            }
        }
    }

    imageComplete(status: number): void {
        let done: boolean;
        switch (status) {
            case IMAGEERROR:
                this.error = true;
                this.allBits = false;
                this.frameBits = false;
                done = true;
                break;
            case STATICIMAGEDONE:
                this.allBits = true;
                done = true;
                break;
            case SINGLEFRAMEDONE:
                this.frameBits = true;
                done = false;
                break;
            default:
                this.aborted = true;
                done = true;
                break;
        }
        if (done) {
            this.source.removeConsumer(this);
            this.consuming = false;
        }
    }
}

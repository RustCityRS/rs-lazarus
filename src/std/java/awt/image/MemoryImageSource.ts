// Copied by rs-lazarus from its std/src/java/awt/image/MemoryImageSource.ts into the RuneScape
// Classic (rev 203.2) client (built 2006-05-25), decompiled to TypeScript on 2026-12-25. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { refreshKept } from '../../../jvm/kept-arrays';
import type { Hashtable } from '../../util/Hashtable';
import { ColorModel } from './ColorModel';
import type { ImageConsumer } from './ImageConsumer';
import type { ImageProducer } from './ImageProducer';

const TOPDOWNLEFTRIGHT = 2;
const COMPLETESCANLINES = 4;
const SINGLEPASS = 8;
const SINGLEFRAME = 16;
const SINGLEFRAMEDONE = 2;
const STATICIMAGEDONE = 3;

// java.awt.image.MemoryImageSource: produces an image from an array of pixels.
export class MemoryImageSource implements ImageProducer {
    private readonly consumers: ImageConsumer[] = [];
    private readonly width: number;
    private readonly height: number;
    private model: ColorModel | null;
    private pixels: Int8Array | Int32Array;
    private offset: number;
    private scan: number;
    private animating = false;
    private fullBuffers = false;

    // java.awt.image.MemoryImageSource.<init>(IILjava/awt/image/ColorModel;[BII)V
    // java.awt.image.MemoryImageSource.<init>(IILjava/awt/image/ColorModel;[III)V
    // java.awt.image.MemoryImageSource.<init>(IILjava/awt/image/ColorModel;[BIILjava/util/Hashtable;)V
    // java.awt.image.MemoryImageSource.<init>(IILjava/awt/image/ColorModel;[IIILjava/util/Hashtable;)V
    constructor(
        w: number,
        h: number,
        cm: ColorModel | null,
        pix: Int8Array | Int32Array | null,
        off: number,
        scan: number,
        props?: Hashtable | null,
    );
    // java.awt.image.MemoryImageSource.<init>(II[III)V
    // java.awt.image.MemoryImageSource.<init>(II[IIILjava/util/Hashtable;)V
    constructor(w: number, h: number, pix: Int32Array | null, off: number, scan: number, props?: Hashtable | null);
    constructor(
        w: number,
        h: number,
        cmOrPix: ColorModel | Int32Array | null,
        pixOrOff: Int8Array | Int32Array | number | null,
        offOrScan: number,
        scanOrProps?: number | Hashtable | null,
        _props?: Hashtable | null,
    ) {
        this.width = w | 0;
        this.height = h | 0;
        if (cmOrPix instanceof Int32Array) {
            // The default RGB model.
            this.model = null;
            this.pixels = cmOrPix;
            this.offset = (pixOrOff as number) | 0;
            this.scan = offOrScan | 0;
        } else {
            this.model = cmOrPix;
            this.pixels = pixOrOff as Int8Array | Int32Array;
            this.offset = offOrScan | 0;
            this.scan = (scanOrProps as number) | 0;
        }
    }

    // java.awt.image.MemoryImageSource.addConsumer(Ljava/awt/image/ImageConsumer;)V
    addConsumer(ic: ImageConsumer | null): void {
        if (ic === null || this.consumers.includes(ic)) {
            return;
        }
        this.consumers.push(ic);
        this.initConsumer(ic);
        this.sendPixels(ic, 0, 0, this.width, this.height);
        if (!this.isConsumer(ic)) {
            return;
        }
        if (this.animating) {
            ic.imageComplete(SINGLEFRAMEDONE);
        } else {
            ic.imageComplete(STATICIMAGEDONE);
            this.removeConsumer(ic);
        }
    }

    // java.awt.image.MemoryImageSource.isConsumer(Ljava/awt/image/ImageConsumer;)Z
    isConsumer(ic: ImageConsumer | null): boolean {
        return ic !== null && this.consumers.includes(ic);
    }

    // java.awt.image.MemoryImageSource.removeConsumer(Ljava/awt/image/ImageConsumer;)V
    removeConsumer(ic: ImageConsumer | null): void {
        const at = ic === null ? -1 : this.consumers.indexOf(ic);
        if (at !== -1) {
            this.consumers.splice(at, 1);
        }
    }

    // java.awt.image.MemoryImageSource.startProduction(Ljava/awt/image/ImageConsumer;)V
    startProduction(ic: ImageConsumer | null): void {
        this.addConsumer(ic);
    }

    // java.awt.image.MemoryImageSource.requestTopDownLeftRightResend(Ljava/awt/image/ImageConsumer;)V
    requestTopDownLeftRightResend(_ic: ImageConsumer | null): void {
    }

    // java.awt.image.MemoryImageSource.setAnimated(Z)V
    setAnimated(animated: boolean): void {
        this.animating = animated;
        if (!animated) {
            for (const ic of [...this.consumers]) {
                ic.imageComplete(STATICIMAGEDONE);
                this.removeConsumer(ic);
            }
        }
    }

    // java.awt.image.MemoryImageSource.setFullBufferUpdates(Z)V
    setFullBufferUpdates(fullBuffers: boolean): void {
        this.fullBuffers = fullBuffers;
    }

    // java.awt.image.MemoryImageSource.newPixels()V
    // java.awt.image.MemoryImageSource.newPixels(IIII)V
    // java.awt.image.MemoryImageSource.newPixels(IIIIZ)V
    // java.awt.image.MemoryImageSource.newPixels([BLjava/awt/image/ColorModel;II)V
    // java.awt.image.MemoryImageSource.newPixels([ILjava/awt/image/ColorModel;II)V
    newPixels(
        xOrPix?: number | Int8Array | Int32Array | null,
        yOrModel?: number | ColorModel | null,
        wOrOff?: number,
        hOrScan?: number,
        frameNotify = true,
    ): void {
        if (xOrPix instanceof Int8Array || xOrPix instanceof Int32Array) {
            this.pixels = xOrPix;
            this.model = (yOrModel as ColorModel | null) ?? null;
            this.offset = (wOrOff ?? 0) | 0;
            this.scan = (hOrScan ?? 0) | 0;
            this.update(0, 0, this.width, this.height, true);
            return;
        }
        if (typeof xOrPix === 'number') {
            this.update(xOrPix | 0, (yOrModel as number) | 0, (wOrOff ?? 0) | 0, (hOrScan ?? 0) | 0, frameNotify);
            return;
        }
        this.update(0, 0, this.width, this.height, true);
    }

    private update(x: number, y: number, w: number, h: number, frameNotify: boolean): void {
        if (!this.animating) {
            return;
        }
        if (this.fullBuffers) {
            x = 0;
            y = 0;
            w = this.width;
            h = this.height;
        } else {
            if (x < 0) {
                w += x;
                x = 0;
            }
            if (y < 0) {
                h += y;
                y = 0;
            }
            w = Math.min(w, this.width - x);
            h = Math.min(h, this.height - y);
        }
        if (w <= 0 || h <= 0) {
            return;
        }
        for (const ic of [...this.consumers]) {
            this.sendPixels(ic, x, y, w, h);
            if (frameNotify && this.isConsumer(ic)) {
                ic.imageComplete(SINGLEFRAMEDONE);
            }
        }
    }

    private initConsumer(ic: ImageConsumer): void {
        ic.setDimensions(this.width, this.height);
        ic.setProperties(null);
        ic.setColorModel(null);
        ic.setHints(
            this.animating
                ? (this.fullBuffers ? TOPDOWNLEFTRIGHT | COMPLETESCANLINES : 0)
                : TOPDOWNLEFTRIGHT | COMPLETESCANLINES | SINGLEPASS | SINGLEFRAME,
        );
    }

    /** Sends the area as default-RGB ints: the consumers here take int pixels only. */
    private sendPixels(ic: ImageConsumer, x: number, y: number, w: number, h: number): void {
        const model = this.model ?? new ColorModel();
        const pixels = this.pixels;
        refreshKept(pixels, this.offset + y * this.scan + x, this.offset + (y + h - 1) * this.scan + x + w);
        const rgb = new Int32Array(w * h);
        let to = 0;
        for (let row = 0; row < h; row++) {
            let from = this.offset + (y + row) * this.scan + x;
            for (let col = 0; col < w; col++) {
                const value = pixels instanceof Int8Array ? pixels[from++] & 0xff : pixels[from++];
                rgb[to++] = this.model === null ? value : model.getRGB(value);
            }
        }
        ic.setPixels(x, y, w, h, null, rgb, 0, w);
    }
}

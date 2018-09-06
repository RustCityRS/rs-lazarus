// Copied by rs-lazarus from its std/src/java/awt/Graphics2D.ts into the Old School RuneScape (rev
// 175) client (built 2018-09-06), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import { canvasDrawnStrings, invalidateDrawnStrings, notifyCanvasPresented } from '../../web/awt-host';
import { AffineTransform } from './geom/AffineTransform';
import { Graphics } from './Graphics';
import type { Image } from './Image';
import type { ImageObserver } from './image/ImageObserver';

// java.awt.Graphics2D
export class Graphics2D extends Graphics {
    // java.awt.Graphics2D.rotate(DDD)V
    rotate(theta: number, x: number, y: number): void {
        if (theta === 0) {
            return;
        }
        if (this.transform === null) {
            this.transform = new AffineTransform();
            this.transform.translate(this.tx, this.ty);
            this.tx = 0;
            this.ty = 0;
        }
        this.transform.rotate(theta, x, y);
    }

    // java.awt.Graphics2D.translate(II)V
    override translate(x: number, y: number): void {
        if (this.transform !== null) {
            this.transform.translate(x, y);
        } else {
            super.translate(x, y);
        }
    }

    // java.awt.Graphics2D.setTransform(Ljava/awt/geom/AffineTransform;)V
    setTransform(value: AffineTransform | null): void {
        const matrix = requireNonNull(value);
        if (matrix.m00 === 1 && matrix.m11 === 1 && matrix.m01 === 0 && matrix.m10 === 0 &&
            matrix.m02 === (matrix.m02 | 0) && matrix.m12 === (matrix.m12 | 0)) {
            this.transform = null;
            this.tx = matrix.m02;
            this.ty = matrix.m12;
            return;
        }
        this.transform ??= new AffineTransform();
        this.transform.setTransform(matrix);
        this.tx = 0;
        this.ty = 0;
    }

    // java.awt.Graphics.drawImage(Ljava/awt/Image;IILjava/awt/image/ImageObserver;)Z
    override drawImage(img: Image | null, x: number, y: number, observer: ImageObserver | null): boolean;
    // java.awt.Graphics2D.drawImage(Ljava/awt/Image;Ljava/awt/geom/AffineTransform;Ljava/awt/image/ImageObserver;)Z
    override drawImage(img: Image | null, transform: AffineTransform | null, observer: ImageObserver | null): boolean;
    // Implements the two java.awt.Graphics2D.drawImage overloads above.
    override drawImage(img: Image | null, xOrTransform: number | AffineTransform | null,
        yOrObserver: number | ImageObserver | null, observer: ImageObserver | null = null): boolean {
        if (img === null) {
            return true;
        }
        if (typeof xOrTransform === 'number' && this.transform === null && !img.$hasDrawingSurface()) {
            return super.drawImage(img, xOrTransform, yOrObserver as number, observer);
        }
        const ctx = this.ctx;
        if (ctx === null) {
            return false;
        }
        const surface = img.$drawingSurface(ctx);
        if (surface === null) {
            return false;
        }
        const x = typeof xOrTransform === 'number' ? xOrTransform : 0;
        const y = typeof yOrObserver === 'number' ? yOrObserver : 0;
        ctx.save();
        try {
            if (this.transform !== null) {
                this.transform.$apply(ctx);
            } else if (this.tx !== 0 || this.ty !== 0) {
                ctx.translate(this.tx, this.ty);
            }
            if (this.clip !== null) {
                const path = new Path2D();
                path.rect(this.clip.x, this.clip.y, this.clip.width, this.clip.height);
                ctx.clip(path);
            }
            if (typeof xOrTransform !== 'number') {
                xOrTransform?.$apply(ctx);
            }
            ctx.imageSmoothingEnabled = false;
            ctx.drawImage(surface, x, y);
        } finally {
            ctx.restore();
        }
        if (this.transform === null && (xOrTransform === null || typeof xOrTransform === 'number')) {
            invalidateDrawnStrings(ctx.canvas, this.tx + x, this.ty + y, img.width, img.height);
        } else {
            canvasDrawnStrings.delete(ctx.canvas);
        }
        notifyCanvasPresented(ctx);
        return true;
    }
}

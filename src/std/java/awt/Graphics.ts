// Copied by rs-lazarus from its std/src/java/awt/Graphics.ts into the Old School RuneScape (rev
// 134) client (built 2017-02-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import {
    canvasDrawnStrings,
    invalidateDrawnStrings,
    notifyCanvasPresented,
} from '../../web/awt-host';
import type { Color } from './Color';
import type { Font } from './Font';
import type { AffineTransform } from './geom/AffineTransform';
import type { Image } from './Image';
import type { ImageObserver } from './image/ImageObserver';
import { Rectangle } from './Rectangle';
import type { Shape } from './Shape';

// java.awt.Graphics
export class Graphics {
    private color = '#000000';
    private fontCss = '12px Helvetica, Arial, sans-serif';
    protected tx = 0;
    protected ty = 0;
    protected clip: Shape = null;
    protected transform: AffineTransform | null = null;
    protected readonly ctx: CanvasRenderingContext2D | null;

    // java.awt.Graphics.<init>()V
    constructor(ctx: CanvasRenderingContext2D | null = null) {
        this.ctx = ctx;
    }

    /** Applies the current Graphics2D transform for this drawing operation. */
    private beginDraw(ctx: CanvasRenderingContext2D): void {
        if (this.transform !== null) {
            ctx.save();
            this.transform.$apply(ctx);
        }
    }

    /** Restores the shared canvas after drawing and invalidates transformed string bounds. */
    private endDraw(ctx: CanvasRenderingContext2D): void {
        if (this.transform !== null) {
            ctx.restore();
            canvasDrawnStrings.delete(ctx.canvas);
        }
        notifyCanvasPresented(ctx);
    }

    // java.awt.Graphics.setColor(Ljava/awt/Color;)V
    setColor(c: Color | null): void {
        if (c) {
            this.color = c.toCss();
        }
    }

    // java.awt.Graphics.setFont(Ljava/awt/Font;)V
    setFont(font: Font | null): void {
        if (font) {
            this.fontCss = font.toCss();
        }
    }

    // java.awt.Graphics.getClip()Ljava/awt/Shape;
    getClip(): Shape {
        return this.clip === null
            ? null
            : new Rectangle(this.clip.x, this.clip.y, this.clip.width, this.clip.height);
    }

    // java.awt.Graphics.getClipBounds()Ljava/awt/Rectangle;
    getClipBounds(): Rectangle | null {
        return this.getClip();
    }

    // java.awt.Graphics.setClip(Ljava/awt/Shape;)V
    // java.awt.Graphics.setClip(IIII)V
    setClip(clipOrX: Shape | number, y?: number, width?: number, height?: number): void {
        if (typeof clipOrX === 'number') {
            this.clip = new Rectangle(clipOrX, y ?? 0, width ?? 0, height ?? 0);
        } else {
            this.clip =
                clipOrX === null
                    ? null
                    : new Rectangle(clipOrX.x, clipOrX.y, clipOrX.width, clipOrX.height);
        }
    }

    // java.awt.Graphics.clipRect(IIII)V
    clipRect(x: number, y: number, width: number, height: number): void {
        if (this.clip === null) {
            this.clip = new Rectangle(x, y, width, height);
            return;
        }
        let tx1 = this.clip.x;
        let ty1 = this.clip.y;
        let tx2 = tx1 + this.clip.width;
        let ty2 = ty1 + this.clip.height;
        const rx2 = x + width;
        const ry2 = y + height;
        if (tx1 < x) {
            tx1 = x;
        }
        if (ty1 < y) {
            ty1 = y;
        }
        if (tx2 > rx2) {
            tx2 = rx2;
        }
        if (ty2 > ry2) {
            ty2 = ry2;
        }
        tx2 -= tx1;
        ty2 -= ty1;
        if (tx2 < -2147483648) {
            tx2 = -2147483648;
        }
        if (ty2 < -2147483648) {
            ty2 = -2147483648;
        }
        this.clip = new Rectangle(tx1, ty1, tx2, ty2);
    }

    // java.awt.Graphics.fillRect(IIII)V
    fillRect(x: number, y: number, w: number, h: number): void {
        if (!this.ctx) {
            return;
        }
        const rx = (x | 0) + this.tx;
        const ry = (y | 0) + this.ty;
        const rw = w | 0;
        const rh = h | 0;
        this.beginDraw(this.ctx);
        this.ctx.fillStyle = this.color;
        this.ctx.fillRect(rx, ry, rw, rh);
        invalidateDrawnStrings(this.ctx.canvas, rx, ry, rw, rh);
        this.endDraw(this.ctx);
    }

    // java.awt.Graphics.clearRect(IIII)V
    clearRect(x: number, y: number, w: number, h: number): void {
        if (!this.ctx) {
            return;
        }
        const rx = (x | 0) + this.tx;
        const ry = (y | 0) + this.ty;
        const rw = w | 0;
        const rh = h | 0;
        this.beginDraw(this.ctx);
        this.ctx.clearRect(rx, ry, rw, rh);
        invalidateDrawnStrings(this.ctx.canvas, rx, ry, rw, rh);
        this.endDraw(this.ctx);
    }

    // java.awt.Graphics.drawRect(IIII)V
    drawRect(x: number, y: number, w: number, h: number): void {
        if (!this.ctx) {
            return;
        }
        const rx = (x | 0) + this.tx;
        const ry = (y | 0) + this.ty;
        const rw = w | 0;
        const rh = h | 0;
        this.beginDraw(this.ctx);
        this.ctx.strokeStyle = this.color;
        this.ctx.lineWidth = 1;
        this.ctx.strokeRect(rx + 0.5, ry + 0.5, rw, rh);
        invalidateDrawnStrings(this.ctx.canvas, rx, ry, rw + 1, rh + 1);
        this.endDraw(this.ctx);
    }

    // java.awt.Graphics.drawString(Ljava/lang/String;II)V
    drawString(str: string | null, x: number, y: number): void {
        if (!this.ctx || !str) {
            return;
        }
        const dx = (x | 0) + this.tx;
        const dy = (y | 0) + this.ty;
        const key = `${this.fontCss}\0${this.color}\0${str}`;
        const canvas = this.ctx.canvas;
        let list = canvas && this.transform === null ? canvasDrawnStrings.get(canvas) : undefined;
        if (list) {
            for (let i = 0; i < list.length; i++) {
                const e = list[i];
                if (e.x === dx && e.y === dy && e.key === key) {
                    return;
                }
            }
        }
        this.beginDraw(this.ctx);
        this.ctx.fillStyle = this.color;
        this.ctx.font = this.fontCss;
        const measuredW = Math.ceil(this.ctx.measureText(str).width);
        const sizeMatch = /(\d+)px/.exec(this.fontCss);
        const fontPx = sizeMatch ? Number(sizeMatch[1]) : 14;
        const left = dx - 2;
        const top = dy - fontPx - 2;
        const boxW = measuredW + 4;
        const boxH = fontPx + Math.ceil(fontPx * 0.4) + 4;
        invalidateDrawnStrings(canvas, left, top, boxW, boxH);
        this.ctx.fillText(str, dx, dy);
        if (canvas && this.transform === null) {
            if (!list) {
                list = [];
                canvasDrawnStrings.set(canvas, list);
            }
            if (list.length >= 64) {
                list.shift();
            }
            list.push({
                x: dx,
                y: dy,
                left,
                top,
                right: left + boxW,
                bottom: top + boxH,
                key,
            });
        }
        this.endDraw(this.ctx);
    }

    // java.awt.Graphics.drawImage(Ljava/awt/Image;IILjava/awt/image/ImageObserver;)Z
    drawImage(img: Image | null, x: number, y: number, observer: ImageObserver | null): boolean {
        if (!this.ctx) {
            return false;
        }
        if (img === null) {
            return true;
        }
        const dx = (x | 0) + this.tx;
        const dy = (y | 0) + this.ty;
        const width = img.getWidth(observer);
        const height = img.getHeight(observer);
        if (width <= 0 || height <= 0) {
            const data = img.readImageData(this.ctx, 0, 0, Math.max(0, width), Math.max(0, height));
            if (data === null) {
                return false;
            }
            this.ctx.putImageData(data, dx, dy);
            invalidateDrawnStrings(this.ctx.canvas, dx, dy, data.width, data.height);
            notifyCanvasPresented(this.ctx);
            return true;
        }
        let left = x | 0;
        let top = y | 0;
        let right = left + width;
        let bottom = top + height;
        if (this.clip !== null) {
            left = Math.max(left, this.clip.x);
            top = Math.max(top, this.clip.y);
            right = Math.min(right, this.clip.x + this.clip.width);
            bottom = Math.min(bottom, this.clip.y + this.clip.height);
        }
        if (left >= right || top >= bottom) {
            return true;
        }
        const dirtyX = left - (x | 0);
        const dirtyY = top - (y | 0);
        const dirtyW = right - left;
        const dirtyH = bottom - top;
        const data = img.readImageData(this.ctx, dirtyX, dirtyY, dirtyW, dirtyH);
        if (data === null) {
            return false;
        }
        if (dirtyX === 0 && dirtyY === 0 && dirtyW === width && dirtyH === height) {
            this.ctx.putImageData(data, dx, dy);
        } else {
            this.ctx.putImageData(data, dx, dy, dirtyX, dirtyY, dirtyW, dirtyH);
        }
        invalidateDrawnStrings(this.ctx.canvas, dx + dirtyX, dy + dirtyY, dirtyW, dirtyH);
        notifyCanvasPresented(this.ctx);
        return true;
    }

    // java.awt.Graphics.translate(II)V
    translate(x: number, y: number): void {
        this.tx = (this.tx + (x | 0)) | 0;
        this.ty = (this.ty + (y | 0)) | 0;
    }

    // java.awt.Graphics.dispose()V
    dispose(): void {
    }
}

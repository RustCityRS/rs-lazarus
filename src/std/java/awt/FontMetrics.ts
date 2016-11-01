// Copied by rs-lazarus from its std/src/java/awt/FontMetrics.ts into the Old School RuneScape (rev
// 125) client (built 2016-11-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Font } from './Font';

// java.awt.FontMetrics
export class FontMetrics {
    // java.awt.FontMetrics.font:Ljava/awt/Font;
    public readonly font: Font | null;
    private readonly ctx: CanvasRenderingContext2D | null;

    // java.awt.FontMetrics.<init>(Ljava/awt/Font;)V
    constructor(font: Font | null, ctx: CanvasRenderingContext2D | null = null) {
        this.font = font;
        this.ctx = ctx;
    }

    // java.awt.FontMetrics.stringWidth(Ljava/lang/String;)I
    stringWidth(str: string | null): number {
        if (!str) {
            return 0;
        }
        if (this.ctx !== null) {
            const prev = this.ctx.font;
            if (this.font) {
                this.ctx.font = this.font.toCss();
            }
            const w = Math.round(this.ctx.measureText(str).width) | 0;
            this.ctx.font = prev;
            return w;
        }
        return Math.round(str.length * ((this.font?.size ?? 12) * 0.6)) | 0;
    }

    // java.awt.FontMetrics.charWidth(C)I
    charWidth(ch: number): number {
        return Math.max(1, this.stringWidth(String.fromCharCode(ch & 0xffff))) | 0;
    }

    // java.awt.FontMetrics.getMaxAscent()I
    getMaxAscent(): number {
        return Math.ceil((this.font?.size ?? 12) * 0.85) | 0;
    }

    // java.awt.FontMetrics.getMaxDescent()I
    getMaxDescent(): number {
        return Math.ceil((this.font?.size ?? 12) * 0.25) | 0;
    }

    // java.awt.FontMetrics.getHeight()I
    getHeight(): number {
        return (this.getMaxAscent() + this.getMaxDescent()) | 0;
    }
}

// Copied by rs-lazarus from its std/src/java/awt/Color.ts into the Old School RuneScape (rev 194)
// client (built 2021-02-05), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Color
export class Color {
    // java.awt.Color.black:Ljava/awt/Color;
    static readonly black = new Color(0, 0, 0);
    // java.awt.Color.BLACK:Ljava/awt/Color;
    static readonly BLACK = Color.black;
    // java.awt.Color.white:Ljava/awt/Color;
    static readonly white = new Color(255, 255, 255);
    // java.awt.Color.yellow:Ljava/awt/Color;
    static readonly yellow = new Color(255, 255, 0);

    public readonly r: number;
    public readonly g: number;
    public readonly b: number;

    // java.awt.Color.<init>(I)V
    constructor(rgb: number);
    // java.awt.Color.<init>(III)V
    constructor(r: number, g: number, b: number);
    // Implements the java.awt.Color.<init> overloads above.
    constructor(rOrRgb: number, g?: number, b?: number) {
        if (g === undefined || b === undefined) {
            this.r = (rOrRgb >> 16) & 255;
            this.g = (rOrRgb >> 8) & 255;
            this.b = rOrRgb & 255;
        } else {
            this.r = rOrRgb;
            this.g = g;
            this.b = b;
        }
    }

    // java.awt.Color.getRGB()I
    getRGB(): number {
        return (0xff000000 | ((this.r & 255) << 16) | ((this.g & 255) << 8) | (this.b & 255)) | 0;
    }

    // Converts java.awt.Color components to the CSS color accepted by the drawing context.
    toCss(): string {
        return `rgb(${this.r & 255}, ${this.g & 255}, ${this.b & 255})`;
    }
}

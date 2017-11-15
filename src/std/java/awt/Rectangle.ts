// Copied by rs-lazarus from its std/src/java/awt/Rectangle.ts into the Old School RuneScape (rev
// 159) client (built 2017-11-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Rectangle
export class Rectangle {
    // java.awt.Rectangle.x:I
    x: number;
    // java.awt.Rectangle.y:I
    y: number;
    // java.awt.Rectangle.width:I
    width: number;
    // java.awt.Rectangle.height:I
    height: number;

    // java.awt.Rectangle.<init>()V
    // java.awt.Rectangle.<init>(IIII)V
    constructor(x = 0, y = 0, width = 0, height = 0) {
        this.x = x | 0;
        this.y = y | 0;
        this.width = width | 0;
        this.height = height | 0;
    }

    // java.awt.Rectangle.setBounds(IIII)V
    setBounds(x: number, y: number, width: number, height: number): void {
        this.x = x | 0;
        this.y = y | 0;
        this.width = width | 0;
        this.height = height | 0;
    }
}

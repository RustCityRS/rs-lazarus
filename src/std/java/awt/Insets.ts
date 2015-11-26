// Copied by rs-lazarus from its std/src/java/awt/Insets.ts into the Old School RuneScape (rev 101)
// client (built 2015-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Insets
export class Insets {
    // java.awt.Insets.top:I
    public top: number;
    // java.awt.Insets.left:I
    public left: number;
    // java.awt.Insets.bottom:I
    public bottom: number;
    // java.awt.Insets.right:I
    public right: number;

    // java.awt.Insets.<init>(IIII)V
    constructor(top: number = 0, left: number = 0, bottom: number = 0, right: number = 0) {
        this.top = top;
        this.left = left;
        this.bottom = bottom;
        this.right = right;
    }
}

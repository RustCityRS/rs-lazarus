// Copied by rs-lazarus from its std/src/java/awt/Point.ts into the Old School RuneScape (rev 187)
// client (built 2019-12-03), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Point
export class Point {
    // java.awt.Point.x:I
    public x: number;
    // java.awt.Point.y:I
    public y: number;

    // java.awt.Point.<init>(II)V
    constructor(x: number = 0, y: number = 0) {
        this.x = x;
        this.y = y;
    }
}

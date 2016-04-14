// Copied by rs-lazarus from its std/src/java/awt/Dimension.ts into the Old School RuneScape (rev
// 112) client (built 2016-04-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Dimension
export class Dimension {
    // java.awt.Dimension.width:I
    public width: number;
    // java.awt.Dimension.height:I
    public height: number;

    // java.awt.Dimension.<init>(II)V
    constructor(width: number = 0, height: number = 0) {
        this.width = width;
        this.height = height;
    }
}

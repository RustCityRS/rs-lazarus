// Copied by rs-lazarus from its std/src/java/awt/image/SampleModel.ts into the Old School RuneScape
// (rev 189) client (built 2020-02-25), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// java.awt.image.SampleModel
export class SampleModel {
    // java.awt.image.SampleModel.width:I
    public readonly width: number;
    // java.awt.image.SampleModel.height:I
    public readonly height: number;

    // Initialises the dimensions used by the java.awt.image.SampleModel shim.
    constructor(width: number, height: number) {
        this.width = width;
        this.height = height;
    }
}

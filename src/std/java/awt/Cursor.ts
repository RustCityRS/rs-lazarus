// Copied by rs-lazarus from its std/src/java/awt/Cursor.ts into the Old School RuneScape (rev 106)
// client (built 2016-01-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

/** A custom cursor's PNG and RGBA pixels, with dimensions and hotspot in the client's original pixels. */
export interface CursorImage {
    readonly url: string;
    readonly pixels: Uint8ClampedArray;
    readonly width: number;
    readonly height: number;
    readonly hotX: number;
    readonly hotY: number;
}

// java.awt.Cursor
export class Cursor {
    // java.awt.Cursor.name:Ljava/lang/String;
    public readonly name: string | null;
    /** The CSS `cursor` value this stands for; null for the platform's default cursor. */
    readonly $css: string | null;
    /** Pixels and hotspot for the browser's native custom cursor. */
    readonly $image: CursorImage | null;

    // Constructs a java.awt.Cursor from its name and browser cursor image.
    constructor(name: string | null = null, css: string | null = null, image: CursorImage | null = null) {
        this.name = name;
        this.$css = css;
        this.$image = image;
    }
}

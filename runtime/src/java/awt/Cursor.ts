/** A custom cursor's picture: a PNG data URL and its RGBA pixels, its size in CSS pixels and its hotspot. */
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
    /** The picture of a custom cursor, which web/canvas-cursor crops near the page's edges. */
    readonly $image: CursorImage | null;

    constructor(name: string | null = null, css: string | null = null, image: CursorImage | null = null) {
        this.name = name;
        this.$css = css;
        this.$image = image;
    }
}

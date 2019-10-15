// Copied by rs-lazarus from its std/src/java/awt/Canvas.ts into the Old School RuneScape (rev 185)
// client (built 2019-10-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Component } from './Component';

// java.awt.Canvas
export class Canvas extends Component {
    /** Optional WebGPU overlay canvas reference attached by `@lazarus/rt/gpu`. */
    $glCanvas: HTMLCanvasElement | null = null;

    // Returns the host drawable for java.awt.Canvas.
    $getHostCanvas(): HTMLCanvasElement | null {
        return this.$canvas;
    }
}

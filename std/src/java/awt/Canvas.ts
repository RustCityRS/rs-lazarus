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

// Copied by rs-lazarus from its std/src/natives/jagex3/sw3d.ts into the RuneScape 2 (rev 646)
// client (built 2011-04-28), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// sw3d: Jagex's native software toolkit (`std/csrc/sw3d`), driven through the JNI bridge.
//
// Its exports are named after sw3d itself (`Java_sw3d_Model_transformPieces`), and the generated
// `$jni.ts` binds the client's natives to them from the `jni` rows of `clients/<revision>/mapping.tsv`.
// The one thing it needs beyond JNI is a way to put a finished frame on screen: `surface_host.c`
// calls `present` with its pixels, and they go onto the canvas the surface was made for.

import { JniLibrary, jniObject } from '../../jvm/jni';
import { invalidateDrawnStrings, notifyCanvasPresented } from '../../web/awt-host';

interface PresentTarget {
    $context2d(): CanvasRenderingContext2D | null;
}

function hasContext(value: unknown): value is PresentTarget {
    return (
        value !== null &&
        typeof value === 'object' &&
        typeof (value as { $context2d?: unknown }).$context2d === 'function'
    );
}

let frame: ImageData | null = null;

function frameOf(ctx: CanvasRenderingContext2D, width: number, height: number): ImageData {
    if (frame === null || frame.width !== width || frame.height !== height) {
        frame =
            typeof ctx.createImageData === 'function'
                ? ctx.createImageData(width, height)
                : new ImageData(width, height);
    }
    return frame;
}

function sw3dImports(lib: JniLibrary): WebAssembly.Imports {
    return {
        lazarus_sw3d: {
            // Shows (srcX, srcY, srcWidth, srcHeight) of a width x height surface at (dstX, dstY).
            present: (
                canvasHandle: number,
                pixelsPtr: number,
                width: number,
                _height: number,
                srcX: number,
                srcY: number,
                srcWidth: number,
                srcHeight: number,
                dstX: number,
                dstY: number,
            ) => {
                const canvas = jniObject(canvasHandle);
                if (!hasContext(canvas)) return;
                const ctx = canvas.$context2d();
                if (ctx === null || srcWidth <= 0 || srcHeight <= 0) return;
                const image = frameOf(ctx, srcWidth, srcHeight);
                const words = new Uint32Array(image.data.buffer, image.data.byteOffset, srcWidth * srcHeight);
                const pixels = new Uint32Array(lib.memory.buffer, pixelsPtr);
                // 0x00RRGGBB per pixel -> RGBA bytes, opaque.
                for (let row = 0; row < srcHeight; row++) {
                    let from = (srcY + row) * width + srcX;
                    let to = row * srcWidth;
                    const end = to + srcWidth;
                    while (to < end) {
                        const rgb = pixels[from++];
                        words[to++] = 0xff000000 | ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >>> 16) & 0xff);
                    }
                }
                ctx.putImageData(image, dstX, dstY);
                invalidateDrawnStrings(ctx.canvas, dstX, dstY, srcWidth, srcHeight);
                notifyCanvasPresented(ctx);
            },
        },
    };
}

export const Sw3dLibrary = {
    /** Instantiates sw3d so that `System.load` of `sw3d.dll` / `libsw3d.so` links its natives. */
    async load(url = '/wasm/sw3d.wasm'): Promise<boolean> {
        return (await JniLibrary.load('sw3d', url, sw3dImports)) !== null;
    },
};

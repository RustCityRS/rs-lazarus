import { expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const out = process.env.OUT ?? fileURLToPath(new URL('../../out/', import.meta.url));
const client = pathToFileURL(resolve(out, 'rs2/592/src') + '/');
const wasm = new URL('../wasm/sw3d.wasm', client);

// Older generated bindings never cleared the depth buffer between camera passes.
const bindings = new URL('$jni.ts', client);
const unavailable = process.env.OUT === undefined && (
    !existsSync(wasm) || !existsSync(bindings) || !readFileSync(bindings, 'utf8').includes('Toolkit.setPaintingCamera583')
);

test.skipIf(unavailable)('592 software ground keeps its offset when a later pass draws scenery', async () => {
    const { class_531: Toolkit, class_188: Matrix } = await import(new URL('index.ts', client).href);
    await import(new URL('$reflection.ts', client).href);
    await import(bindings.href);
    const { Sw3dLibrary } = await import(new URL('std/natives/jagex3/sw3d.ts', client).href);
    const { Canvas } = await import(new URL('std/java/awt/Canvas.ts', client).href);
    expect(await Sw3dLibrary.load(wasm.href)).toBe(true);
    let frame = new Uint8ClampedArray(0);
    const canvas = new Canvas();
    canvas.$context2d = () => ({
        createImageData: (width: number, height: number) => ({ width, height, data: new Uint8ClampedArray(width * height * 4) }),
        putImageData: (image: ImageData) => { frame = image.data; },
    });
    canvas.setSize(64, 64);
    const toolkit = await Toolkit.method_3119(null, 0, canvas, 2, null);
    toolkit.method_788(32, 32, 256, 256);
    toolkit.method_792(20, 5000);
    toolkit.method_843(1);
    toolkit.method_851(0xffffff, 1, 1, 0, -1, 1);
    const camera = new Matrix();
    camera.method_1306(170, -384, -210, 14336, 0, 0);

    function tile(height: number, colour: number) {
        const heights = Array.from({ length: 4 }, () => new Int32Array(4).fill(height));
        const ground = toolkit.method_802(3, 3, heights, heights, 128, 0, 0);
        ground.method_725(1, 1, Int32Array.of(0, 128, 0, 0, 0, 128), null,
            Int32Array.of(0, 0, 128, 0, 128, 0), null, new Int32Array(6).fill(colour), null,
            new Int32Array(6).fill(-1), new Int32Array(6).fill(128), 0, 0, 0, false);
        ground.method_727();
        return ground;
    }

    // The Varrock fountain sits eight units below the plaza. Two triangles at each
    // height isolate the depth comparison from the model's animation and texture.
    const paving = tile(0, 10291);
    const water = tile(8, 38119);
    function draw(offset: number) {
        toolkit.method_781(camera);
        toolkit.method_842(3000, offset);
        paving.method_1873(new Float32Array()); // ground pass, no lights
        toolkit.method_842(3000, 227.25);
        paving.method_714(1, 1);
        water.method_714(1, 1);
        toolkit.field_5358.method_1321();
        const index = (32 * 64 + 32) * 4;
        return Array.from(frame.slice(index, index + 3));
    }
    // The level-zero scene uses 201 * 1.5 for ground and 151.5 * 1.5 for scenery.
    const stone = draw(227.25);
    expect(stone[0]).toBeGreaterThan(stone[2]);
    const blue = draw(301.5);
    expect(blue[2]).toBeGreaterThan(blue[0]);
    expect(draw(227.25)).toEqual(stone);
    toolkit.method_1313();
});

import { expect, test } from 'bun:test';
import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';

const client = new URL('../../out/rs2/742/src/', import.meta.url);
const wasm = new URL('../wasm/sw3d.wasm', client);

// Exercises the generated JNI bindings and the compiled C renderer together after a 742 decompile.
test.skipIf(!existsSync(wasm))('742 enters Software, renders both projections and re-enters after Safe Mode', async () => {
    const { Toolkit, SseToolkit, NativeLibraryLoader, Sw3dHeap, ModelUnlit, Matrix43, Matrix4f, PickCapsule } =
        await import(new URL('index.ts', client).href);
    await import(new URL('$reflection.ts', client).href);
    await import(new URL('$jni.ts', client).href);
    const { Sw3dLibrary } = await import(new URL('std/natives/jagex3/sw3d.ts', client).href);
    const { File } = await import(new URL('std/java/io/File.ts', client).href);
    const { Canvas } = await import(new URL('std/java/awt/Canvas.ts', client).href);
    expect(await Sw3dLibrary.load(wasm.href)).toBe(true);
    const loader = new NativeLibraryLoader(null);
    loader.extractedFiles.put('sw3d', new File('/sw3d.dll'));
    NativeLibraryLoader.manager = loader;

    let frame = new Uint8ClampedArray(0);
    const canvas = new Canvas();
    canvas.$context2d = () => ({
        createImageData: (width: number, height: number) => ({ width, height, data: new Uint8ClampedArray(width * height * 4) }),
        putImageData: (image: ImageData) => { frame = image.data; },
    });
    canvas.setSize(16, 10);
    const textures = { getTextureCount: () => 0 };
    const toolkit = await Toolkit.createToolkit(2, canvas, textures, null, 0, 16, 10);
    expect(toolkit).toBeInstanceOf(SseToolkit);
    expect(toolkit.getCurrentThreadContext().nativeid).toBeGreaterThan(0n);
    canvas.setSize(64, 48);
    toolkit.resizeCanvasSurface(canvas, 64, 48);
    toolkit.resetProjection();
    toolkit.resetClipping();
    toolkit.setBufferHeap(new Sw3dHeap(toolkit, 128 * 1024));
    const mesh = new ModelUnlit(3, 2, 0);
    mesh.addVertex(-8, -6, 16);
    mesh.addVertex(8, -6, 16);
    mesh.addVertex(0, 6, 16);
    mesh.addFace(0, 1, 2, 0, -1, 20000, 0, -1);
    mesh.addFace(2, 1, 0, 0, -1, 20000, 0, -1);
    const model = toolkit.createModel(mesh, 0x80000, 0, 64, 768);
    toolkit.setAmbientIntensity(1);
    toolkit.setSun(0xffffff, 1, 1, 0, -1, 1);
    const transform = new Matrix43();
    const ortho = new Matrix4f();
    ortho.setOrthographic(-16, 16, -12, 12, 2, 100);
    const perspective = new Matrix4f();
    perspective.setFrustum(-2, 2, -1.5, 1.5, 2, 100);
    // Original Windows x86_64 sw3d.dll, same mesh, camera, fog defaults and 64x48 framebuffer, as RGBA.
    for (const [projection, digest] of [
        [ortho, '8aac39caeaa7faa9073fc9df526179c629f204ffe0908538d6ce235105e31f24'],
        [perspective, '29324ddf8002241b07560d48a975b4c4ac07e69d84b2a034eaa9e91897fcd934'],
    ]) {
        toolkit.setProjectionMatrix(projection);
        toolkit.GA(3, 0x405060);
        const capsule = new PickCapsule();
        model.render(transform, capsule, 0);
        expect(capsule.visible).toBe(true);
        expect(model.pick(32, 24, transform, true, 0)).toBe(true);
        expect(toolkit.getRenderTarget().present()).toBe(0);
        expect(createHash('sha256').update(frame).digest('hex')).toBe(digest);
    }
    toolkit.releaseToolkitSlot();
    const safe = await Toolkit.createToolkit(0, canvas, textures, null, 0, 64, 48);
    safe.releaseToolkitSlot();
    const next = await Toolkit.createToolkit(2, canvas, textures, null, 0, 64, 48);
    next.GA(3, 0x123456);
    expect(next.getRenderTarget().present()).toBe(0);
    expect(Array.from(frame.subarray(-4))).toEqual([0x12, 0x34, 0x56, 0xff]);
    next.releaseToolkitSlot();
});

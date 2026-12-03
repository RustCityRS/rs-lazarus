import { expect, test } from 'bun:test';
import { ScaledCanvasPresenter } from '../src/web/scaler';

test('a native-size canvas presents directly, including a resize while a scaled paint is queued', async () => {
    const frames: FrameRequestCallback[] = [];
    const visible: boolean[] = [];
    let adapters = 0;
    let copies = 0;
    let submits = 0;
    const noop = () => {};
    const texture = { createView: () => ({}), destroy: noop };
    const pass = { setPipeline: noop, setBindGroup: noop, draw: noop, end: noop };
    const device = {
        lost: new Promise(() => {}),
        queue: {
            writeBuffer: noop,
            copyExternalImageToTexture() { copies++; },
            submit() { submits++; },
        },
        createShaderModule: noop,
        createSampler: () => ({}),
        createBuffer: () => ({ destroy: noop }),
        createRenderPipeline: () => ({ getBindGroupLayout: noop }),
        createTexture: () => texture,
        createBindGroup: () => ({}),
        createCommandEncoder: () => ({ beginRenderPass: () => pass, finish: noop }),
        destroy: noop,
    };
    const gpu = {
        getPreferredCanvasFormat: () => 'bgra8unorm',
        async requestAdapter() {
            adapters++;
            return { requestDevice: async () => device };
        },
    };
    const oldGpu = Object.getOwnPropertyDescriptor(navigator, 'gpu');
    const oldRaf = Object.getOwnPropertyDescriptor(globalThis, 'requestAnimationFrame');
    const source = { width: 900, height: 600 } as HTMLCanvasElement;
    const target = { getContext: () => ({ configure() {}, getCurrentTexture: () => texture }) } as unknown as HTMLCanvasElement;
    const scaler = new ScaledCanvasPresenter(source, target, (shown) => visible.push(shown));
    try {
        Object.defineProperty(navigator, 'gpu', { configurable: true, value: gpu });
        Object.defineProperty(globalThis, 'requestAnimationFrame', { configurable: true, value: (f: FrameRequestCallback) => frames.push(f) });
        scaler.resize(900, 600);
        scaler.requestFrame();
        expect([adapters, frames.length, copies, submits]).toEqual([0, 0, 0, 0]);

        scaler.resize(1350, 900);
        await new Promise((resolve) => setTimeout(resolve, 0));
        scaler.requestFrame();
        expect(frames.length).toBe(1);
        frames.shift()!(0);
        expect([target.width, target.height, copies, submits]).toEqual([1350, 900, 1, 1]);
        expect(visible).toEqual([true]);

        scaler.requestFrame();
        scaler.resize(900, 600);
        frames.shift()!(0);
        expect([copies, submits]).toEqual([1, 1]);
        expect(visible).toEqual([true, false]);

        scaler.resize(600, 400);
        frames.shift()!(0);
        expect([adapters, copies, submits]).toEqual([1, 2, 2]);
        expect(visible).toEqual([true, false, true]);
    } finally {
        scaler.destroy();
        if (oldGpu) Object.defineProperty(navigator, 'gpu', oldGpu);
        else Reflect.deleteProperty(navigator, 'gpu');
        if (oldRaf) Object.defineProperty(globalThis, 'requestAnimationFrame', oldRaf);
        else Reflect.deleteProperty(globalThis, 'requestAnimationFrame');
    }
});

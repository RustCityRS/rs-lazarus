import { expect, test } from 'bun:test';
import { BrowserGlCanvas } from '../src/gpu';
import { Cursor } from '../src/java/awt/Cursor';
import { Frame } from '../src/java/awt/Frame';
import { GraphicsDevice } from '../src/java/awt/GraphicsDevice';
import { BufferedImage } from '../src/java/awt/image/BufferedImage';
import { Point } from '../src/java/awt/Point';
import { Toolkit } from '../src/java/awt/Toolkit';
import { applyCanvasCursor, refreshCanvasCursor, trackCanvasCursor } from '../src/web/canvas-cursor';
import { ScaledCanvasPresenter } from '../src';

test('AWT fullscreen offers smaller logical modes and retains the desktop mode for restoration', () => {
    const original = Object.getOwnPropertyDescriptor(globalThis, 'window');
    const screen = { width: 1280, height: 720 };
    const view = { devicePixelRatio: 2, screen };
    try {
        Object.defineProperty(globalThis, 'window', { configurable: true, value: view });
        const device = new GraphicsDevice();
        const native = device.getDisplayMode();
        const modes = device.getDisplayModes();
        expect(modes.map(mode => [mode!.getWidth(), mode!.getHeight()])).toEqual([
            [2560, 1440], [800, 600], [1024, 768],
        ]);

        const frame = new Frame();
        device.setFullScreenWindow(frame);
        device.setDisplayMode(modes[1]);
        expect(frame.getSize()).toEqual({ width: 800, height: 600 });
        expect(device.getDisplayModes().some(mode => native.equals(mode))).toBe(true);
        expect(device.getDisplayMode().equals(modes[1])).toBe(true);
        device.setDisplayMode(native);
        expect(frame.getSize()).toEqual({ width: 2560, height: 1440 });
        device.setFullScreenWindow(null);

        view.devicePixelRatio = 1;
        screen.width = 800;
        screen.height = 600;
        expect(device.getDisplayModes().map(mode => [mode!.getWidth(), mode!.getHeight()])).toEqual([[800, 600]]);
    } finally {
        if (original) {
            Object.defineProperty(globalThis, 'window', original);
        } else {
            Reflect.deleteProperty(globalThis, 'window');
        }
    }
});

test('native cursor hover defers edge PNGs and keeps the scaled hotspot on each viewport boundary', () => {
    const originalDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
    const originalImageData = Object.getOwnPropertyDescriptor(globalThis, 'ImageData');
    const view = { devicePixelRatio: 1, addEventListener() {}, removeEventListener() {} };
    const root = Object.assign(new EventTarget(), { style: { cursor: '' }, clientWidth: 800, clientHeight: 600 });
    let encodes = 0;
    const doc = { defaultView: view, documentElement: root, createElement() {
        let left = 0, top = 0;
        return {
            width: 0, height: 0,
            getContext: () => ({ putImageData(_: unknown, x: number, y: number) { left = -x; top = -y; } }),
            toDataURL() { encodes++; return `crop-${left}-${top}-${this.width}-${this.height}`; },
        };
    } };
    Object.assign(root, { ownerDocument: doc });
    const canvas = { ownerDocument: doc, style: {}, hasAttribute: () => true, width: 800, height: 600,
        getBoundingClientRect: () => ({ width: 800, height: 600 }) } as unknown as HTMLCanvasElement;
    const cursor = (w: number, h: number, x: number, y: number) => new Cursor(null, null, {
        width: w, height: h, hotX: x, hotY: y, pixels: new Uint8ClampedArray(w * h * 4), url: `crop-0-0-${w}-${h}`,
    });
    function move(x: number, y: number): void {
        root.dispatchEvent(Object.assign(new Event('pointermove'), { clientX: x, clientY: y, pointerType: 'mouse' }));
    }
    function firstFittingCrop(x: number, y: number): number[] | undefined {
        for (const match of root.style.cursor.matchAll(/url\(crop-(\d+)-(\d+)-(\d+)-(\d+)\) (\d+) (\d+)/g)) {
            const [left, top, w, h, hotX, hotY] = match.slice(1).map(Number);
            if (x >= hotX && y >= hotY && x - hotX + w <= 800 && y - hotY + h <= 600) {
                return [left, top, w, h, left + hotX, top + hotY];
            }
        }
    }
    try {
        Object.defineProperty(globalThis, 'document', { configurable: true, value: doc });
        Object.defineProperty(globalThis, 'ImageData', { configurable: true, value: class {
            } });
        applyCanvasCursor(canvas, cursor(1, 1, 0, 0));
        move(400, 300);
        const sprite = cursor(12, 9, 3, 2);
        encodes = 0;
        applyCanvasCursor(canvas, sprite);
        expect(encodes).toBe(1);
        expect(firstFittingCrop(400, 300)).toEqual([0, 0, 12, 9, 3, 2]);
        move(500, 350);
        expect(encodes).toBe(1);

        for (const scale of [1, 2, 4]) {
            applyCanvasCursor(canvas, sprite, { width: 800 / scale, height: 600 / scale });
            const w = 12 * scale, h = 9 * scale, hotX = 3 * scale, hotY = 2 * scale;
            for (const [x, y] of [[799, 300], [400, 599], [0, 300], [400, 0], [799, 599], [0, 0], [0, 599], [799, 0]]) {
                move(x, y);
                const left = x === 0 ? hotX : 0, top = y === 0 ? hotY : 0;
                const right = x === 799 ? hotX + 1 : w, bottom = y === 599 ? hotY + 1 : h;
                expect(firstFittingCrop(x, y)).toEqual([left, top, right - left, bottom - top, hotX, hotY]);
            }
            for (const [x, y] of [[2, 3], [797, 596], [797, 4], [2, 596], [42, 300], [400, 300]]) {
                move(x, y);
                const left = Math.max(0, hotX - x), top = Math.max(0, hotY - y);
                expect(firstFittingCrop(x, y)).toEqual([left, top, Math.min(w, hotX + 800 - x) - left, Math.min(h, hotY + 600 - y) - top, hotX, hotY]);
            }
        }
    } finally {
        applyCanvasCursor(canvas, null);
        if (originalDocument) Object.defineProperty(globalThis, 'document', originalDocument);
        else Reflect.deleteProperty(globalThis, 'document');
        if (originalImageData) Object.defineProperty(globalThis, 'ImageData', originalImageData);
        else Reflect.deleteProperty(globalThis, 'ImageData');
    }
});

test('AWT action changes reuse native sprites and display geometry across default and custom cursors', () => {
    const oldDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
    const oldImageData = Object.getOwnPropertyDescriptor(globalThis, 'ImageData');
    let encodes = 0, boxReads = 0, viewportReads = 0, displayedWidth = 800;
    const viewport = Object.assign(new EventTarget(), { scale: 1, offsetLeft: 0, offsetTop: 0 });
    Object.defineProperties(viewport, {
        width: { get() { viewportReads++; return displayedWidth; } },
        height: { get() { viewportReads++; return 600; } },
    });
    const win = Object.assign(new EventTarget(), { visualViewport: viewport, devicePixelRatio: 1 });
    const root = Object.assign(new EventTarget(), { style: { cursor: '' } });
    const doc = { defaultView: win, documentElement: root, createElement() {
        let shade = 0;
        return { width: 0, height: 0,
            getContext: () => ({ putImageData(image: ImageData) { shade = image.data[2]; } }),
            toDataURL() { encodes++; return `sprite-${shade}-${this.width}x${this.height}`; },
        };
    } };
    Object.assign(root, { ownerDocument: doc });
    const canvas = { ownerDocument: doc, hasAttribute: () => true, style: { cursor: '' }, width: 800, height: 600,
        getBoundingClientRect() { boxReads++; return { width: displayedWidth, height: 600 }; } } as unknown as HTMLCanvasElement;
    const image = new BufferedImage(24, 24, 2);
    const pixels = new Int32Array(24 * 24);
    const hot = new Point(7, 8);
    function show(shade: number): void {
        pixels.fill(0xff000000 | shade);
        image.setRGB(0, 0, 24, 24, pixels, 0, 24);
        const cursor = Toolkit.getDefaultToolkit().createCustomCursor(image, hot, 'action');
        applyCanvasCursor(canvas, cursor);
        expect(root.style.cursor).toContain(`url(sprite-${shade}-24x24) 7 8`);
    }
    function move(x: number): void {
        root.dispatchEvent(Object.assign(new Event('pointermove'), { clientX: x, clientY: 300, pointerType: 'mouse' }));
    }
    try {
        Object.defineProperty(globalThis, 'document', { configurable: true, value: doc });
        Object.defineProperty(globalThis, 'ImageData', { configurable: true, value: class {
                constructor(readonly data: Uint8ClampedArray) {
                }
            } });
        trackCanvasCursor(canvas);
        move(799);
        show(21);
        expect(root.style.cursor).toContain('url(sprite-21-8x24) 7 8');
        expect(encodes).toBeLessThanOrEqual(4);
        move(400);
        show(32);
        const counts = [encodes, boxReads, viewportReads];
        for (let i = 0; i < 30; i++) {
            applyCanvasCursor(canvas, null);
            move(400 + i);
            show(i % 2 ? 21 : 32);
        }
        expect([encodes, boxReads, viewportReads]).toEqual(counts);
        // A real resize while the default cursor is showing must invalidate the cached box.
        applyCanvasCursor(canvas, null);
        displayedWidth = 400;
        viewport.dispatchEvent(new Event('resize'));
        refreshCanvasCursor(canvas);
        applyCanvasCursor(canvas, Toolkit.getDefaultToolkit().createCustomCursor(image, hot, 'action'));
        expect(root.style.cursor).toContain('12x12');
        expect(boxReads).toBe(counts[1] + 1);
    } finally {
        applyCanvasCursor(canvas, null);
        if (oldDocument) Object.defineProperty(globalThis, 'document', oldDocument);
        else Reflect.deleteProperty(globalThis, 'document');
        if (oldImageData) Object.defineProperty(globalThis, 'ImageData', oldImageData);
        else Reflect.deleteProperty(globalThis, 'ImageData');
    }
});

test('changing only the native cursor on an observed ancestor skips WebGPU overlay layout', () => {
    const original = Object.getOwnPropertyDescriptor(globalThis, 'MutationObserver');
    let notify!: (records: Partial<MutationRecord>[]) => void;
    let syncs = 0, cursor = '', position = 'relative';
    const view = { addEventListener() {}, removeEventListener() {} };
    const doc = { defaultView: view, createElement: () => ({ style: {}, setAttribute() {}, remove() { syncs++; } }) };
    const style = { length: 2, item: (i: number) => i ? 'cursor' : 'position',
        getPropertyValue: (name: string) => name === 'cursor' ? cursor : position, getPropertyPriority: () => '' };
    const root = { ownerDocument: doc, parentElement: null, style } as unknown as HTMLElement;
    const input = { isConnected: false, ownerDocument: doc, parentElement: root, style } as unknown as HTMLCanvasElement;
    let canvas: BrowserGlCanvas | undefined;
    try {
        Object.defineProperty(globalThis, 'MutationObserver', { configurable: true, value: class {
                constructor(callback: typeof notify) {
                    notify = callback;
                }
                observe() {
                }
                disconnect() {
                }
            } });
        canvas = new BrowserGlCanvas(input);
        const initial = syncs;
        cursor = 'url(an-edge-crop.png), auto';
        notify([{ type: 'attributes', attributeName: 'style', target: root }]);
        expect(syncs).toBe(initial);
        position = 'absolute';
        notify([{ type: 'attributes', attributeName: 'style', target: root }]);
        expect(syncs).toBe(initial + 1);
    } finally {
        canvas?.dispose();
        if (original) Object.defineProperty(globalThis, 'MutationObserver', original);
        else Reflect.deleteProperty(globalThis, 'MutationObserver');
    }
});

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

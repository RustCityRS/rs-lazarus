import { expect, test } from 'bun:test';
import { Component } from '../src/java/awt/Component';
import type { MouseEvent } from '../src/java/awt/event/MouseEvent';
import { notifyCanvasPresented } from '../src/web/awt-host';
import { attachPageInput } from '../src/web/page-input';

for (const model of ['pointer', 'mouse'] as const) {
    test(`${model} input delivers wheel-button drags and scrolls as distinct AWT events`, () => {
        const page = new EventTarget();
        const canvas = Object.assign(new EventTarget(), {
            width: 100, height: 50, focus() {},
            getBoundingClientRect: () => ({ left: 10, top: 2, width: 50, height: 25 })
        }) as unknown as HTMLCanvasElement;
        const prevWindow = Object.getOwnPropertyDescriptor(globalThis, 'window');
        const prevPointer = Object.getOwnPropertyDescriptor(globalThis, 'PointerEvent');
        Object.defineProperty(globalThis, 'window', { configurable: true, value: page });
        Object.defineProperty(globalThis, 'PointerEvent', { configurable: true, value: model === 'pointer' ? Event : undefined });
        const records: Array<[string, number, number, number, number]> = [];
        const record = (kind: string) => (e: MouseEvent | null) => {
            records.push([kind, e!.getButton(), e!.getModifiers(), e!.getX(), e!.getY()]);
        };
        const component = new Component();
        component.addMouseListener({
            mousePressed: record('press'), mouseReleased: record('release'),
            mouseClicked() {}, mouseEntered() {}, mouseExited() {}
        });
        component.addMouseMotionListener({ mouseDragged: record('drag'), mouseMoved: record('move') });
        component.addMouseWheelListener({ mouseWheelMoved: e => record('wheel ' + e!.getWheelRotation())(e) });
        const detach = attachPageInput(canvas, { input: e => component.$input(e), wantsWheel: () => true });
        const send = (target: EventTarget, kind: string, button: number, buttons: number, x = 20) => {
            const ev = Object.assign(new Event(model + kind, { cancelable: true }), {
                pointerType: 'mouse', button, buttons, clientX: x, clientY: 12
            });
            target.dispatchEvent(ev);
            return ev;
        };
        try {
            expect(send(canvas, 'down', 1, 4).defaultPrevented).toBe(true);
            send(page, 'move', -1, 4, 72);
            send(page, 'up', 1, 0, 72);
            canvas.dispatchEvent(Object.assign(new Event('wheel', { cancelable: true }), { deltaY: -50, clientX: 20, clientY: 12 }));
            expect(records.splice(0)).toEqual([
                ['press', 2, 8, 20, 20], ['drag', 0, 8, 124, 20], ['release', 2, 8, 124, 20], ['wheel -1', 0, 0, 20, 20]
            ]);

            send(canvas, 'down', 0, 1);
            if (model === 'pointer') {
                // Additional button changes arrive as pointermove until the last button is released.
                send(page, 'move', 1, 5);
                send(page, 'move', 0, 4);
            } else {
                send(canvas, 'down', 1, 5);
                send(page, 'up', 0, 4);
            }
            page.dispatchEvent(new Event('blur'));
            send(page, 'up', 1, 0);
            expect(records.filter(r => r[0] !== 'drag')).toEqual([
                ['press', 1, 16, 20, 20], ['press', 2, 8, 20, 20], ['release', 1, 16, 20, 20], ['release', 2, 8, 20, 20]
            ]);
        } finally {
            detach();
            if (prevPointer) Object.defineProperty(globalThis, 'PointerEvent', prevPointer);
            else Reflect.deleteProperty(globalThis, 'PointerEvent');
            if (prevWindow) Object.defineProperty(globalThis, 'window', prevWindow);
            else Reflect.deleteProperty(globalThis, 'window');
        }
    });
}

test('touch picks the new target on the first tap, even between two game redraws', async () => {
    class Canvas extends EventTarget {
        width = 765;
        height = 503;
        getContext() { return null; }
        getBoundingClientRect() { return { left: 10, top: 20, width: 382.5, height: 251.5 }; }
    }
    const canvas = new Canvas();
    const globals = { window: canvas, PointerEvent: Event, HTMLCanvasElement: Canvas };
    const previous = Object.getOwnPropertyDescriptors(globalThis);
    for (const [key, value] of Object.entries(globals)) {
        Object.defineProperty(globalThis, key, { configurable: true, value });
    }
    const send = (kind: string, x: number, y: number, time = 0) => {
        const event = Object.assign(new Event('pointer' + kind), {
            pointerType: 'touch', pointerId: 1, clientX: x, clientY: y, screenX: x, screenY: y
        });
        Object.defineProperty(event, 'timeStamp', { value: time });
        canvas.dispatchEvent(event);
    };
    const component = new Component();
    let hover = 'door';
    let menu = hover;
    const clicks: string[] = [];
    const redraw = async () => {
        // Rev 289 chooses the default action during redraw, then consumes it on the next tick.
        menu = hover;
        notifyCanvasPresented({ canvas } as unknown as CanvasRenderingContext2D);
        await Promise.resolve();
    };
    try {
        component.attachCanvas(canvas as unknown as HTMLCanvasElement);
        component.addMouseMotionListener({
            mouseMoved(e) { hover = e!.getX() + ',' + e!.getY(); },
            mouseDragged() { clicks.push('drag'); }
        });
        component.addMouseListener({
            mousePressed(e) { clicks.push(`press ${e!.getButton()} ${menu} at ${e!.getX()},${e!.getY()}`); },
            mouseReleased(e) { clicks.push(`release ${e!.getButton()} at ${e!.getX()},${e!.getY()}`); },
            mouseClicked() {}, mouseEntered() {}, mouseExited() {}
        });

        send('down', 146, 107);
        expect(hover).toBe('272,174');
        send('up', 148, 108);
        expect(clicks).toEqual([]);
        await redraw();
        expect(clicks).toEqual(['press 1 272,174 at 272,174']);
        await Bun.sleep(55);
        expect(clicks.splice(0)).toEqual(['press 1 272,174 at 272,174', 'release 1 at 272,174']);

        send('down', 100, 80);
        await redraw();
        send('up', 101, 80, 600);
        expect(clicks.splice(0)).toEqual(['press 3 180,120 at 180,120']);

        send('down', 90, 100);
        send('move', 200, 100);
        send('up', 200, 100);
        await redraw();
        expect(clicks.splice(0)).toEqual(['release 3 at 180,120']);
        expect(hover).toBe('160,160');

        send('down', 310, 140);
        send('move', 320, 150);
        send('up', 325, 155);
        await redraw();
        expect(clicks).toEqual(['press 1 600,240 at 600,240', 'drag', 'release 1 at 630,270']);
    } finally {
        component.detachCanvas();
        for (const key of Object.keys(globals)) {
            if (previous[key]) Object.defineProperty(globalThis, key, previous[key]);
            else Reflect.deleteProperty(globalThis, key);
        }
    }
});

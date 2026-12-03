import { expect, test } from 'bun:test';
import { Component } from '../src/java/awt/Component';
import type { MouseEvent } from '../src/java/awt/event/MouseEvent';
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

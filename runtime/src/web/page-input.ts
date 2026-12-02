// The page's input for a client canvas: keyboard, mouse, wheel, touch (as mouse and camera keys)
// and the on-screen keyboard, turned into AWT-level events for a sink. On the main thread the
// sink is the component itself; for a client in a worker it posts the events to the worker.

import { isFocusLostSuppressed } from './awt-host';
import { MobileKeyboard } from './mobile-keyboard';
import { BrowserPointerSurface, type CameraKey } from './touch-surface';

/** One AWT-level input event, as a component's listeners receive it. */
export type AwtInput =
    | { k: 'mouse'; kind: 'pressed' | 'released' | 'moved' | 'dragged' | 'entered' | 'exited'; x: number; y: number; secondary: boolean }
    | { k: 'key'; kind: 'pressed' | 'released' | 'typed'; keyCode: number; keyChar: number; modifiers: number }
    | { k: 'wheel'; x: number; y: number; rotation: number }
    | { k: 'focus'; gained: boolean };

export interface AwtInputSink {
    input(event: AwtInput): void;
    /** Whether anything listens for the wheel (the page only takes wheel events over from the browser then). */
    wantsWheel(): boolean;
}

function mapDomKey(e: KeyboardEvent): { keyCode: number; keyChar: number; modifiers: number } {
    const code = e.keyCode | 0;
    const modifiers = (e.shiftKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.altKey ? 8 : 0);
    if (e.key.length === 1) {
        return { keyCode: code, keyChar: e.key.charCodeAt(0), modifiers };
    }
    switch (e.key) {
        case 'Backspace':
            return { keyCode: 8, keyChar: 8, modifiers };
        case 'Tab':
            return { keyCode: 9, keyChar: 9, modifiers };
        case 'Enter':
            return { keyCode: 10, keyChar: 10, modifiers };
        case 'Escape':
            return { keyCode: 27, keyChar: 27, modifiers };
        case 'Delete':
            return { keyCode: 127, keyChar: 127, modifiers };
        default:
            return { keyCode: code, keyChar: 65535, modifiers };
    }
}

/**
 * Listens to the page's input on `canvas` and hands it to `sink` as AWT events.
 * `canvasSize` gives the canvas's size in its own pixels (a canvas whose drawing moved to a worker
 * can no longer report it). Returns a function that stops listening.
 */
export function attachPageInput(
    canvas: HTMLCanvasElement,
    sink: AwtInputSink,
    canvasSize: () => { width: number; height: number } = () => canvas,
): () => void {
    const touchArrows = new Set<CameraKey>();
    const key = (kind: 'pressed' | 'released' | 'typed', keyCode: number, keyChar: number, modifiers = 0) =>
        sink.input({ k: 'key', kind, keyCode, keyChar, modifiers });
    const mouse = (kind: 'pressed' | 'released' | 'moved' | 'dragged' | 'entered' | 'exited', x: number, y: number, secondary: boolean) =>
        sink.input({ k: 'mouse', kind, x, y, secondary });

    canvas.tabIndex = 0;

    const dispatchDomKeyDown = (ev: KeyboardEvent): void => {
        if (ev.key === 'Tab' || ev.key === 'Backspace' || ev.key.startsWith('Arrow') || ev.key === ' ') {
            ev.preventDefault();
        }
        const { keyCode, keyChar, modifiers } = mapDomKey(ev);
        if (touchArrows.has(keyCode as CameraKey)) {
            if (!ev.repeat) {
                touchArrows.delete(keyCode as CameraKey);
            }
            return;
        }
        key('pressed', keyCode, keyChar, modifiers);
        if (keyChar !== 65535 && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
            key('typed', 0, keyChar, modifiers);
        }
    };

    const dispatchDomKeyUp = (ev: KeyboardEvent): void => {
        const { keyCode, keyChar, modifiers } = mapDomKey(ev);
        if (touchArrows.has(keyCode as CameraKey)) return;
        key('released', keyCode, keyChar, modifiers);
    };

    const keyboard = new MobileKeyboard(canvas, {
        onTypeKey: (keyCode, keyChar) => {
            key('pressed', keyCode, keyChar);
            if (keyChar !== 65535) key('typed', 0, keyChar);
            key('released', keyCode, keyChar);
        },
        onKeyDown: dispatchDomKeyDown,
        onKeyUp: dispatchDomKeyUp,
    });

    if (typeof window.matchMedia === 'function' && window.matchMedia('(pointer: coarse)').matches) {
        keyboard.showToggleButton();
    }

    const releaseTouchArrows = (): void => {
        if (touchArrows.size === 0) return;
        for (const k of touchArrows) key('released', k, 65535);
        touchArrows.clear();
    };

    const pointer = new BrowserPointerSurface(
        canvas,
        {
            onMousePressed: (x, y, secondary) => mouse('pressed', x, y, secondary),
            onMouseReleased: (x, y, secondary) => mouse('released', x, y, secondary),
            onMouseMoved: (x, y, secondary) => mouse('moved', x, y, secondary),
            onMouseDragged: (x, y, secondary) => mouse('dragged', x, y, secondary),
            onMouseEntered: (x, y) => mouse('entered', x, y, false),
            onMouseExited: (x, y) => mouse('exited', x, y, false),
            onCameraKey: (k, down) => {
                if (touchArrows.has(k) === down) return;
                if (down) touchArrows.add(k);
                else touchArrows.delete(k);
                key(down ? 'pressed' : 'released', k, 65535);
            },
            onFocusGained: () => sink.input({ k: 'focus', gained: true }),
            onFocusLost: () => {
                if (isFocusLostSuppressed()) {
                    canvas.focus();
                    return;
                }
                releaseTouchArrows();
                sink.input({ k: 'focus', gained: false });
            },
            onTouchInput: () => {
                keyboard.showToggleButton();
            },
            onMouseInput: () => {
                keyboard.hide();
                keyboard.hideToggleButton();
            },
            onTap: () => {
                if (keyboard.displayed) {
                    keyboard.hide();
                }
            },
        },
        canvasSize,
    );

    const abort = new AbortController();
    canvas.addEventListener('keydown', dispatchDomKeyDown, { signal: abort.signal });
    canvas.addEventListener('keyup', dispatchDomKeyUp, { signal: abort.signal });
    canvas.addEventListener(
        'wheel',
        (ev: WheelEvent) => {
            if (!sink.wantsWheel()) return;
            ev.preventDefault();
            const rotation = ev.deltaY === 0 ? 0 : ev.deltaY > 0 ? 1 : -1;
            const rect = canvas.getBoundingClientRect();
            const size = canvasSize();
            const sx = rect.width > 0 ? size.width / rect.width : 1;
            const sy = rect.height > 0 ? size.height / rect.height : 1;
            const x = Math.round((ev.clientX - rect.left) * sx) | 0;
            const y = Math.round((ev.clientY - rect.top) * sy) | 0;
            sink.input({ k: 'wheel', x, y, rotation });
        },
        { signal: abort.signal, passive: false },
    );

    return () => {
        pointer.destroy();
        keyboard.destroy();
        abort.abort();
        touchArrows.clear();
    };
}

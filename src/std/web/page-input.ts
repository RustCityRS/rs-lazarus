// Copied by rs-lazarus from its std/src/web/page-input.ts into the Old School RuneScape (rev 162)
// client (built 2018-01-30), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The page's input for a client canvas: keyboard, mouse, wheel, touch (as mouse and camera keys)
// and the on-screen keyboard, turned into AWT-level events for a sink. On the main thread the
// sink is the component itself; for a client in a worker it posts the events to the worker.

import { afterCanvasPaint, isFocusLostSuppressed } from './awt-host';
import { MobileKeyboard } from './mobile-keyboard';
import { BrowserPointerSurface, type CameraKey, holdTap, MouseInputKind, type TouchAction } from './touch-surface';

// Static screens and GL overlays may never paint the AWT canvas.
const TOUCH_PAINT_TIMEOUT_MS = 80;

export const enum AwtInputType {
    Mouse,
    Key,
    Wheel,
    Focus,
}

export const enum KeyInputKind {
    Pressed,
    Released,
    Typed,
}

/** One AWT-level input event, as a component's listeners receive it. */
export type AwtInput =
    | { k: AwtInputType.Mouse; kind: MouseInputKind; x: number; y: number; button: number; modifiers: number; touch?: TouchAction }
    | { k: AwtInputType.Key; kind: KeyInputKind; keyCode: number; keyChar: number; modifiers: number }
    | { k: AwtInputType.Wheel; x: number; y: number; rotation: number }
    | { k: AwtInputType.Focus; gained: boolean };

export interface AwtInputSink {
    input(event: AwtInput): void;
    /** Whether anything listens for the wheel (the page only takes wheel events over from the browser then). */
    wantsWheel(): boolean;
}

/**
 * The older clients act on the menu from the last redraw. Wait on the drawing thread
 * so even a down/up pair delivered together to a busy worker gets a redraw in between.
 */
export function canvasInput(canvas: HTMLCanvasElement, deliver: (event: AwtInput) => void) {
    let cancelWait: (() => void) | null = null;
    let releaseTap: (() => void) | null = null;
    let pending: AwtInput[] | null = null;

    function reset(): void {
        cancelWait?.();
        cancelWait = null;
        pending = null;
        releaseTap?.();
    }

    function flush(): void {
        const events = pending;
        reset();
        if (events) for (const event of events) input(event);
    }

    function input(event: AwtInput): void {
        if (event.k === AwtInputType.Focus && !event.gained) reset();
        if (event.k === AwtInputType.Mouse) {
            if (cancelWait && (pending || event.touch === 'tap' || event.touch === 'drag')) {
                // Keep subsequent motion and releases behind a queued press.
                (pending ??= []).push(event);
                return;
            }
            if (cancelWait || event.touch === 'start' || event.kind === MouseInputKind.Pressed) reset();
            if (event.touch === 'start') {
                const unsubscribe = afterCanvasPaint(canvas, flush);
                const timer = setTimeout(flush, TOUCH_PAINT_TIMEOUT_MS);
                cancelWait = () => {
                    unsubscribe();
                    clearTimeout(timer);
                };
            } else if (event.touch === 'tap') {
                // Start the hold here so a busy worker cannot receive press and release together.
                releaseTap = holdTap(() => {
                    releaseTap = null;
                    deliver({ ...event, kind: MouseInputKind.Released, touch: undefined });
                });
            }
        }
        deliver(event);
    }

    return { input, reset };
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
    const key = (kind: KeyInputKind, keyCode: number, keyChar: number, modifiers = 0) =>
        sink.input({ k: AwtInputType.Key, kind, keyCode, keyChar, modifiers });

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
        key(KeyInputKind.Pressed, keyCode, keyChar, modifiers);
        if (keyChar !== 65535 && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
            key(KeyInputKind.Typed, 0, keyChar, modifiers);
        }
    };

    const dispatchDomKeyUp = (ev: KeyboardEvent): void => {
        const { keyCode, keyChar, modifiers } = mapDomKey(ev);
        if (touchArrows.has(keyCode as CameraKey)) return;
        key(KeyInputKind.Released, keyCode, keyChar, modifiers);
    };

    const keyboard = new MobileKeyboard(canvas, {
        onTypeKey: (keyCode, keyChar) => {
            key(KeyInputKind.Pressed, keyCode, keyChar);
            if (keyChar !== 65535) key(KeyInputKind.Typed, 0, keyChar);
            key(KeyInputKind.Released, keyCode, keyChar);
        },
        onKeyDown: dispatchDomKeyDown,
        onKeyUp: dispatchDomKeyUp,
    });

    if (typeof window.matchMedia === 'function' && window.matchMedia('(pointer: coarse)').matches) {
        keyboard.showToggleButton();
    }

    const releaseTouchArrows = (): void => {
        if (touchArrows.size === 0) return;
        for (const k of touchArrows) key(KeyInputKind.Released, k, 65535);
        touchArrows.clear();
    };

    const pointer = new BrowserPointerSurface(
        canvas,
        {
            onMouse: (kind, x, y, button, modifiers) => sink.input({ k: AwtInputType.Mouse, kind, x, y, button, modifiers }),
            onTouchAction: (touch, x, y, button, modifiers) => {
                const kind = touch === 'start' ? MouseInputKind.Moved : MouseInputKind.Pressed;
                sink.input({ k: AwtInputType.Mouse, kind, x, y, button, modifiers, touch });
            },
            onCameraKey: (k, down) => {
                if (touchArrows.has(k) === down) return;
                if (down) touchArrows.add(k);
                else touchArrows.delete(k);
                key(down ? KeyInputKind.Pressed : KeyInputKind.Released, k, 65535);
            },
            onFocusGained: () => sink.input({ k: AwtInputType.Focus, gained: true }),
            onFocusLost: () => {
                if (isFocusLostSuppressed()) {
                    canvas.focus();
                    return;
                }
                releaseTouchArrows();
                sink.input({ k: AwtInputType.Focus, gained: false });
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
            sink.input({ k: AwtInputType.Wheel, x, y, rotation });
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

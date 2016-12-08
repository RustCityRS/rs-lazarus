// Copied by rs-lazarus from its std/src/web/touch-surface.ts into the Old School RuneScape (rev
// 129) client (built 2016-12-08), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { canvasContentBounds, type CanvasRect } from './canvas-bounds';

export const enum TouchArea {
    Scene = 0,
    Interface = 1,
    Other = 2,
}

/** Standard JVM/DOM arrow key codes used for 1-finger scene camera panning. */
export const enum CameraKey {
    Left = 37,
    Up = 38,
    Right = 39,
    Down = 40,
}

export const enum MouseInputKind {
    Pressed,
    Released,
    Moved,
    Dragged,
    Entered,
    Exited,
}

export type TouchAction = 'start' | 'tap' | 'drag';

export interface PointerSurfaceCallbacks {
    onMouse(kind: MouseInputKind, x: number, y: number, button: number, modifiers: number): void;
    /** Hosts drawing on another thread can handle touch targeting and tap timing there. */
    onTouchAction?(action: TouchAction, x: number, y: number, button: number, modifiers: number): void;
    onCameraKey(key: CameraKey, down: boolean): void;
    onFocusGained(): void;
    onFocusLost(): void;
    onTouchInput?(): void;
    onMouseInput?(): void;
    onTap?(x: number, y: number, clientX: number, clientY: number): void;
}

interface TouchContact {
    readonly id: number;
    readonly area: TouchArea;
    readonly pressX: number;
    readonly pressY: number;
    readonly startScreenX: number;
    readonly startScreenY: number;
    readonly startedAt: number;
    lastScreenX: number;
    lastScreenY: number;
    dragging: boolean;
    horizontal: CameraKey | null;
    vertical: CameraKey | null;
}

const SCENE_PAN_THRESHOLD_PX = 20;
const INTERFACE_DRAG_THRESHOLD_PX = 5;
const LONG_PRESS_RIGHT_CLICK_MS = 500;
const TAP_HOLD_MS = 40;

/** Hold a synthetic click across a 50 Hz game tick. Returns a way to release it early. */
export function holdTap(release: () => void): () => void {
    const timer = setTimeout(release, TAP_HOLD_MS);
    return () => {
        clearTimeout(timer);
        release();
    };
}

// DOM button indices are left, middle, right. The corresponding MouseEvent.buttons bits are 1, 4, 2.
const DOM_BUTTON_BITS = [1, 4, 2];
// java.awt.event.InputEvent.BUTTON1_MASK, BUTTON2_MASK, BUTTON3_MASK (getModifiers).
const LEFT_MASK = 16, MIDDLE_MASK = 8, RIGHT_MASK = 4;

/**
 * Revision-agnostic touch region classifier:
 * - In classic fixed-aspect RS2 viewports (`<= 800x600`), the upper-left ~67%×67% is the 3D scene
 *   (1-finger drag pans the camera), while the right sidebar and bottom chatbox are interface regions
 *   (1-finger drag drags items/scrollbars).
 * - In larger/resizable viewports, the main center canvas is the scene while the bottom chat and
 *   right sidebar margins remain draggable interface zones.
 */
export function classifyTouchArea(x: number, y: number, width: number, height: number): TouchArea {
    if (width <= 0 || height <= 0) return TouchArea.Other;
    if (width <= 800 && height <= 600) {
        const sceneRight = Math.floor(width * 0.675);
        const sceneBottom = Math.floor(height * 0.675);
        return x >= 0 && x < sceneRight && y >= 0 && y < sceneBottom
            ? TouchArea.Scene
            : TouchArea.Interface;
    }
    const sidebarLeft = width - 245;
    const chatTop = height - 165;
    if (x >= sidebarLeft && y >= height - 340) return TouchArea.Interface;
    if (x < 520 && y >= chatTop) return TouchArea.Interface;
    return TouchArea.Scene;
}

/**
 * Unified desktop mouse + mobile touch surface for any HTML5 `<canvas>` hosting a decompiled
 * RS2 `JComponent`/`JApplet`.
 *
 * - Mouse pointers pass straight through with exact JVM `MouseListener`/`MouseMotionListener` semantics.
 * - Touch pointers support:
 *   - Short tap → left-click (held 40ms across a 50 Hz game tick)
 *   - Long press (≥ 500ms) → right-click (`isMetaDown() === true`)
 *   - 1-finger drag in scene → synthetic arrow-key camera panning
 *   - 1-finger drag in sidebar/chatbox → real mouse drag (inventory/scrollbars)
 *   - 2-finger pinch-zoom → native browser zoom via `touch-action: pinch-zoom`
 */
export class BrowserPointerSurface {
    private readonly ac = new AbortController();
    private contact: TouchContact | null = null;
    private releaseTap: (() => void) | null = null;
    private mouseButtons = 0;
    private mouseX = 0;
    private mouseY = 0;
    private cachedBounds: CanvasRect | null = null;
    private cachedCanvasW = -1;
    private cachedCanvasH = -1;
    private boundsObserver: ResizeObserver | null = null;
    private styleObserver: MutationObserver | null = null;
    private lastStyleKey = '';

    /** `canvasSize`: the canvas's size in its own pixels (see `attachPageInput`). */
    constructor(
        private readonly canvas: HTMLCanvasElement,
        private readonly callbacks: PointerSurfaceCallbacks,
        private readonly canvasSize: () => { width: number; height: number } = () => canvas,
    ) {
        if (canvas.style) {
            canvas.style.touchAction = 'pinch-zoom';
            this.lastStyleKey = this.layoutStyleKey();
        }
        this.bindBoundsInvalidation();
        this.bindPointerEvents();
    }

    destroy(): void {
        this.releaseMouseButtons();
        this.cancelTouch();
        this.releaseTap?.();
        this.boundsObserver?.disconnect();
        this.boundsObserver = null;
        this.styleObserver?.disconnect();
        this.styleObserver = null;
        this.cachedBounds = null;
        this.ac.abort();
    }

    private layoutStyleKey(): string {
        const s = this.canvas.style;
        if (!s) {
            return '';
        }
        return `${s.left}|${s.top}|${s.width}|${s.height}|${s.margin}|${s.padding}|${s.border}|${s.boxSizing}|${s.transform}|${s.display}|${s.objectFit}`;
    }

    private bindBoundsInvalidation(): void {
        const invalidate = (): void => {
            this.cachedBounds = null;
        };
        const signal = this.ac.signal;
        if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
            window.addEventListener('resize', invalidate, { passive: true, signal });
            window.addEventListener('scroll', invalidate, { passive: true, capture: true, signal });
        }
        if (typeof ResizeObserver !== 'undefined') {
            this.boundsObserver = new ResizeObserver(invalidate);
            this.boundsObserver.observe(this.canvas);
        }
        if (typeof MutationObserver !== 'undefined' && typeof Node !== 'undefined' && this.canvas instanceof Node) {
            this.styleObserver = new MutationObserver((records) => {
                let styleOnly = records.length > 0;
                for (let i = 0; i < records.length; i++) {
                    if (records[i].attributeName !== 'style') {
                        styleOnly = false;
                        break;
                    }
                }
                if (styleOnly) {
                    const key = this.layoutStyleKey();
                    if (key === this.lastStyleKey) {
                        return;
                    }
                    this.lastStyleKey = key;
                }
                this.cachedBounds = null;
            });
            this.styleObserver.observe(this.canvas, { attributes: true, attributeFilter: ['style', 'class'] });
        }
    }

    private toCanvasPos(ev: MouseEvent): [number, number] {
        const { width: w, height: h } = this.canvasSize();
        if (this.cachedBounds === null || this.cachedCanvasW !== w || this.cachedCanvasH !== h) {
            this.cachedBounds = canvasContentBounds(this.canvas, undefined, { width: w, height: h });
            this.cachedCanvasW = w;
            this.cachedCanvasH = h;
        }
        const rect = this.cachedBounds;
        const scaleX = rect.width > 0 ? w / rect.width : 1;
        const scaleY = rect.height > 0 ? h / rect.height : 1;
        return [
            Math.floor((ev.clientX - rect.left) * scaleX) | 0,
            Math.floor((ev.clientY - rect.top) * scaleY) | 0,
        ];
    }

    private bindPointerEvents(): void {
        const signal = this.ac.signal;
        const hasPointerEvents = typeof PointerEvent !== 'undefined';
        const releaseTarget: GlobalEventHandlers = typeof window !== 'undefined' && typeof window.addEventListener === 'function' ? window : this.canvas;

        this.canvas.addEventListener('contextmenu', (ev) => ev.preventDefault(), { signal });

        if (hasPointerEvents) {
            this.canvas.addEventListener(
                'pointerenter',
                (ev) => {
                    if (ev.pointerType === 'mouse') {
                        this.mouseEvent(MouseInputKind.Entered, ev);
                    }
                },
                { signal },
            );
            this.canvas.addEventListener(
                'pointerleave',
                (ev) => {
                    if (ev.pointerType === 'mouse') {
                        this.mouseEvent(MouseInputKind.Exited, ev);
                    }
                },
                { signal },
            );
            this.canvas.addEventListener('pointerdown', (ev) => this.handlePointerDown(ev), { signal });
            releaseTarget.addEventListener('pointermove', (ev) => {
                if (ev.target === this.canvas || (ev.pointerType === 'mouse' && this.mouseButtons !== 0)) {
                    this.handlePointerMove(ev);
                }
            }, { signal });
            releaseTarget.addEventListener('pointerup', (ev) => this.handlePointerUp(ev), { signal });
            const onCancel = (ev: PointerEvent): void => {
                if (ev.pointerType === 'mouse') {
                    this.releaseMouseButtons();
                } else if (this.contact !== null && this.contact.id === ev.pointerId) {
                    this.cancelTouch();
                }
            };
            this.canvas.addEventListener('pointercancel', onCancel, { signal });
            this.canvas.addEventListener('lostpointercapture', onCancel, { signal });
            this.canvas.addEventListener('touchend', (ev) => ev.preventDefault(), { signal, passive: false });
        } else {
            this.canvas.addEventListener('mousedown', (ev) => this.mouseEvent(MouseInputKind.Pressed, ev), { signal });
            releaseTarget.addEventListener('mouseup', (ev) => this.mouseEvent(MouseInputKind.Released, ev), { signal });
            releaseTarget.addEventListener('mousemove', (ev) => {
                if (ev.target === this.canvas || this.mouseButtons !== 0) {
                    this.mouseEvent(MouseInputKind.Moved, ev);
                }
            }, { signal });
            this.canvas.addEventListener('mouseenter', (ev) => this.mouseEvent(MouseInputKind.Entered, ev), { signal });
            this.canvas.addEventListener('mouseleave', (ev) => this.mouseEvent(MouseInputKind.Exited, ev), { signal });
        }

        this.canvas.addEventListener('focus', () => this.callbacks.onFocusGained(), { signal });
        this.canvas.addEventListener('blur', () => {
            this.releaseMouseButtons();
            this.callbacks.onFocusLost();
        }, { signal });

        if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
            window.addEventListener(
                'blur',
                () => {
                    this.releaseMouseButtons();
                    this.cancelTouch();
                    this.releaseTap?.();
                    this.callbacks.onFocusLost();
                },
                { signal },
            );
        }
    }

    /** Translates DOM button changes and held buttons into MouseEvent.getButton and InputEvent.getModifiers. */
    private mouseEvent(kind: MouseInputKind, ev: MouseEvent): void {
        let button = 0;
        let buttons = this.mouseButtons;
        if (kind === MouseInputKind.Pressed || kind === MouseInputKind.Released) {
            const bit = DOM_BUTTON_BITS[ev.button];
            const pressed = kind === MouseInputKind.Pressed;
            if (!bit || pressed === ((buttons & bit) !== 0)) {
                return;
            }
            if (pressed) {
                this.releaseTap?.();
                this.cancelTouch();
                this.callbacks.onMouseInput?.();
                this.canvas.focus();
                if (ev.button === 1) {
                    ev.preventDefault();
                } // The browser otherwise starts middle-button autoscroll.
                this.mouseButtons |= bit;
            } else {
                this.mouseButtons &= ~bit;
            }
            button = ev.button + 1;
            buttons = bit; // Legacy AWT press and release modifiers identify the button that changed.
        } else if (kind === MouseInputKind.Moved && buttons !== 0) {
            kind = MouseInputKind.Dragged;
        }
        const modifiers = (ev.shiftKey ? 1 : 0) | (ev.ctrlKey ? 2 : 0) | (ev.metaKey ? 4 : 0) | (ev.altKey ? 8 : 0)
            | (buttons & 1 ? LEFT_MASK : 0) | (buttons & 4 ? MIDDLE_MASK : 0) | (buttons & 2 ? RIGHT_MASK : 0);
        [this.mouseX, this.mouseY] = this.toCanvasPos(ev);
        this.callbacks.onMouse(kind, this.mouseX, this.mouseY, button, modifiers);
    }

    /** Releases an interrupted AWT drag at its last coordinates when the canvas loses focus or pointer capture. */
    private releaseMouseButtons(): void {
        if (this.mouseButtons === 0) {
            return;
        }
        const buttons = this.mouseButtons;
        this.mouseButtons = 0;
        const masks = [LEFT_MASK, MIDDLE_MASK, RIGHT_MASK];
        for (let i = 0; i < DOM_BUTTON_BITS.length; i++) {
            if (buttons & DOM_BUTTON_BITS[i]) {
                this.callbacks.onMouse(MouseInputKind.Released, this.mouseX, this.mouseY, i + 1, masks[i]);
            }
        }
    }

    private touchAction(action: TouchAction, x: number, y: number, button: number, modifiers: number): void {
        if (this.callbacks.onTouchAction) {
            this.callbacks.onTouchAction(action, x, y, button, modifiers);
            return;
        }
        const kind = action === 'start' ? MouseInputKind.Moved : MouseInputKind.Pressed;
        this.callbacks.onMouse(kind, x, y, button, modifiers);
        if (action === 'tap') {
            this.releaseTap = holdTap(() => {
                this.releaseTap = null;
                this.callbacks.onMouse(MouseInputKind.Released, x, y, button, modifiers);
            });
        }
    }

    private handlePointerDown(ev: PointerEvent): void {
        if (ev.pointerType === 'mouse') {
            this.mouseEvent(MouseInputKind.Pressed, ev);
            return;
        }

        this.releaseTap?.();
        const [x, y] = this.toCanvasPos(ev);
        // Second finger down → cancel active 1-finger gesture so native pinch-zoom takes over cleanly
        if (this.contact !== null) {
            this.cancelTouch();
            return;
        }

        this.callbacks.onTouchInput?.();
        try {
            this.canvas.setPointerCapture(ev.pointerId);
        } catch {
            // Synthetic events may not support pointer capture.
        }
        this.contact = {
            id: ev.pointerId,
            area: classifyTouchArea(x, y, this.canvasSize().width, this.canvasSize().height),
            pressX: x,
            pressY: y,
            startScreenX: ev.screenX,
            startScreenY: ev.screenY,
            lastScreenX: ev.screenX,
            lastScreenY: ev.screenY,
            startedAt: ev.timeStamp,
            dragging: false,
            horizontal: null,
            vertical: null,
        };
        // Older clients build the action under the mouse during redraw. Give them the
        // position as soon as the finger lands, before deciding between tap, drag and pan.
        this.touchAction('start', x, y, 0, 0);
    }

    private setPanAxis(touch: TouchContact, isVertical: boolean, key: CameraKey): void {
        const prev = isVertical ? touch.vertical : touch.horizontal;
        if (prev === key) {
            return;
        }
        if (prev !== null) {
            this.callbacks.onCameraKey(prev, false);
        }
        this.callbacks.onCameraKey(key, true);
        if (isVertical) {
            touch.vertical = key;
        } else {
            touch.horizontal = key;
        }
    }

    private handlePointerMove(ev: PointerEvent): void {
        if (ev.pointerType === 'mouse') {
            // While another button is held, Pointer Events reports a new press or release in pointermove.
            if (this.mouseButtons !== 0 && ev.button >= 0 && DOM_BUTTON_BITS[ev.button]) {
                this.mouseEvent((ev.buttons & DOM_BUTTON_BITS[ev.button]) !== 0 ? MouseInputKind.Pressed : MouseInputKind.Released, ev);
            }
            this.mouseEvent(MouseInputKind.Moved, ev);
            return;
        }

        const [x, y] = this.toCanvasPos(ev);
        const touch = this.contact;
        if (touch === null || touch.id !== ev.pointerId) {
            return;
        }

        if (touch.dragging) {
            this.callbacks.onMouse(MouseInputKind.Dragged, x, y, 0, LEFT_MASK);
            return;
        }

        const dist = Math.max(
            Math.abs(ev.screenX - touch.startScreenX),
            Math.abs(ev.screenY - touch.startScreenY),
        );
        if (touch.area === TouchArea.Scene && dist > SCENE_PAN_THRESHOLD_PX) {
            if (ev.screenX !== touch.lastScreenX) {
                this.setPanAxis(touch, false, ev.screenX < touch.lastScreenX ? CameraKey.Right : CameraKey.Left);
            }
            if (ev.screenY !== touch.lastScreenY) {
                this.setPanAxis(touch, true, ev.screenY < touch.lastScreenY ? CameraKey.Down : CameraKey.Up);
            }
        } else if (touch.area === TouchArea.Interface && dist > INTERFACE_DRAG_THRESHOLD_PX) {
            touch.dragging = true;
            this.touchAction('drag', touch.pressX, touch.pressY, 1, LEFT_MASK);
            this.callbacks.onMouse(MouseInputKind.Dragged, x, y, 0, LEFT_MASK);
        }
        touch.lastScreenX = ev.screenX;
        touch.lastScreenY = ev.screenY;
    }

    private handlePointerUp(ev: PointerEvent): void {
        if (ev.pointerType === 'mouse') {
            this.mouseEvent(MouseInputKind.Released, ev);
            return;
        }

        const touch = this.contact;
        if (touch === null || touch.id !== ev.pointerId) {
            return;
        }
        this.contact = null;

        if (touch.dragging) {
            const [x, y] = this.toCanvasPos(ev);
            this.callbacks.onMouse(MouseInputKind.Moved, x, y, 0, 0);
            this.callbacks.onMouse(MouseInputKind.Released, x, y, 1, LEFT_MASK);
            return;
        }
        if (touch.horizontal !== null || touch.vertical !== null) {
            if (touch.horizontal !== null) {
                this.callbacks.onCameraKey(touch.horizontal, false);
            }
            if (touch.vertical !== null) {
                this.callbacks.onCameraKey(touch.vertical, false);
            }
            return;
        }

        // Ignore small movements on lift so the press hits the target we hovered.
        const { pressX: x, pressY: y } = touch;
        const isLongPress = ev.timeStamp - touch.startedAt >= LONG_PRESS_RIGHT_CLICK_MS;
        const button = isLongPress ? 3 : 1;
        const mask = isLongPress ? RIGHT_MASK : LEFT_MASK;
        this.touchAction('tap', x, y, button, mask);
        this.callbacks.onTap?.(x, y, ev.clientX, ev.clientY);
    }

    private cancelTouch(): void {
        const touch = this.contact;
        if (touch === null) {
            return;
        }
        this.contact = null;
        if (touch.dragging) {
            this.callbacks.onMouse(MouseInputKind.Released, touch.pressX, touch.pressY, 1, LEFT_MASK);
        }
        if (touch.horizontal !== null) {
            this.callbacks.onCameraKey(touch.horizontal, false);
        }
        if (touch.vertical !== null) {
            this.callbacks.onCameraKey(touch.vertical, false);
        }
    }
}

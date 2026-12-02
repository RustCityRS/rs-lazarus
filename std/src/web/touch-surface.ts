import { canvasContentBounds, type CanvasRect } from './canvas-bounds';

export enum TouchArea {
    Scene = 0,
    Interface = 1,
    Other = 2,
}

/** Standard JVM/DOM arrow key codes used for 1-finger scene camera panning. */
export enum CameraKey {
    Left = 37,
    Up = 38,
    Right = 39,
    Down = 40,
}

export interface PointerSurfaceCallbacks {
    onMousePressed(x: number, y: number, secondary: boolean): void;
    onMouseReleased(x: number, y: number, secondary: boolean): void;
    onMouseMoved(x: number, y: number, secondary: boolean): void;
    onMouseDragged(x: number, y: number, secondary: boolean): void;
    onMouseEntered(x: number, y: number): void;
    onMouseExited(x: number, y: number): void;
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
    private mouseDown = false;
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
        if (!s) return '';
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
                    if (key === this.lastStyleKey) return;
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

        this.canvas.addEventListener('contextmenu', (ev) => ev.preventDefault(), { signal });

        if (hasPointerEvents) {
            this.canvas.addEventListener(
                'pointerenter',
                (ev) => {
                    if (ev.pointerType === 'mouse') {
                        const [x, y] = this.toCanvasPos(ev);
                        this.callbacks.onMouseEntered(x, y);
                    }
                },
                { signal },
            );
            this.canvas.addEventListener(
                'pointerleave',
                (ev) => {
                    if (ev.pointerType === 'mouse') {
                        const [x, y] = this.toCanvasPos(ev);
                        this.callbacks.onMouseExited(x, y);
                    }
                },
                { signal },
            );
            this.canvas.addEventListener('pointerdown', (ev) => this.handlePointerDown(ev), { signal });
            this.canvas.addEventListener('pointermove', (ev) => this.handlePointerMove(ev), { signal });
            if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
                window.addEventListener('pointerup', (ev) => this.handlePointerUp(ev), { signal });
            } else {
                this.canvas.addEventListener('pointerup', (ev) => this.handlePointerUp(ev), { signal });
            }
            const onCancel = (ev: PointerEvent): void => {
                if (this.contact !== null && this.contact.id === ev.pointerId) {
                    this.cancelTouch();
                }
            };
            this.canvas.addEventListener('pointercancel', onCancel, { signal });
            this.canvas.addEventListener('lostpointercapture', onCancel, { signal });
            this.canvas.addEventListener('touchend', (ev) => ev.preventDefault(), { signal, passive: false });
        } else {
            // Fallback for headless environments without PointerEvent
            this.canvas.addEventListener(
                'mousedown',
                (ev) => {
                    this.canvas.focus();
                    this.mouseDown = true;
                    const [x, y] = this.toCanvasPos(ev);
                    this.callbacks.onMousePressed(x, y, ev.button === 2 || ev.metaKey);
                },
                { signal },
            );
            this.canvas.addEventListener(
                'mouseup',
                (ev) => {
                    this.mouseDown = false;
                    const [x, y] = this.toCanvasPos(ev);
                    this.callbacks.onMouseReleased(x, y, ev.button === 2 || ev.metaKey);
                },
                { signal },
            );
            this.canvas.addEventListener(
                'mousemove',
                (ev) => {
                    const [x, y] = this.toCanvasPos(ev);
                    const secondary = (ev.buttons & 2) !== 0;
                    if (this.mouseDown) this.callbacks.onMouseDragged(x, y, secondary);
                    else this.callbacks.onMouseMoved(x, y, secondary);
                },
                { signal },
            );
            this.canvas.addEventListener(
                'mouseenter',
                (ev) => {
                    const [x, y] = this.toCanvasPos(ev);
                    this.callbacks.onMouseEntered(x, y);
                },
                { signal },
            );
            this.canvas.addEventListener(
                'mouseleave',
                (ev) => {
                    const [x, y] = this.toCanvasPos(ev);
                    this.callbacks.onMouseExited(x, y);
                },
                { signal },
            );
        }

        this.canvas.addEventListener('focus', () => this.callbacks.onFocusGained(), { signal });
        this.canvas.addEventListener('blur', () => this.callbacks.onFocusLost(), { signal });

        if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
            window.addEventListener(
                'blur',
                () => {
                    this.mouseDown = false;
                    this.cancelTouch();
                    this.releaseTap?.();
                    this.callbacks.onFocusLost();
                },
                { signal },
            );
        }
    }

    private handlePointerDown(ev: PointerEvent): void {
        this.releaseTap?.();
        const [x, y] = this.toCanvasPos(ev);
        if (ev.pointerType === 'mouse') {
            this.cancelTouch();
            this.callbacks.onMouseInput?.();
            this.canvas.focus();
            this.mouseDown = true;
            this.callbacks.onMousePressed(x, y, ev.button === 2 || ev.metaKey);
            return;
        }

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
    }

    private setPanAxis(touch: TouchContact, isVertical: boolean, key: CameraKey): void {
        const prev = isVertical ? touch.vertical : touch.horizontal;
        if (prev === key) return;
        if (prev !== null) this.callbacks.onCameraKey(prev, false);
        this.callbacks.onCameraKey(key, true);
        if (isVertical) touch.vertical = key;
        else touch.horizontal = key;
    }

    private handlePointerMove(ev: PointerEvent): void {
        const [x, y] = this.toCanvasPos(ev);
        if (ev.pointerType === 'mouse') {
            const secondary = (ev.buttons & 2) !== 0;
            if (this.mouseDown) this.callbacks.onMouseDragged(x, y, secondary);
            else this.callbacks.onMouseMoved(x, y, secondary);
            return;
        }

        const touch = this.contact;
        if (touch === null || touch.id !== ev.pointerId) return;

        if (touch.dragging) {
            this.callbacks.onMouseDragged(x, y, false);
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
            this.callbacks.onMouseMoved(touch.pressX, touch.pressY, false);
            this.callbacks.onMousePressed(touch.pressX, touch.pressY, false);
            this.callbacks.onMouseDragged(x, y, false);
        }
        touch.lastScreenX = ev.screenX;
        touch.lastScreenY = ev.screenY;
    }

    private handlePointerUp(ev: PointerEvent): void {
        const [x, y] = this.toCanvasPos(ev);
        if (ev.pointerType === 'mouse') {
            if (!this.mouseDown) return;
            this.mouseDown = false;
            this.callbacks.onMouseReleased(x, y, ev.button === 2 || ev.metaKey);
            return;
        }

        const touch = this.contact;
        if (touch === null || touch.id !== ev.pointerId) return;
        this.contact = null;

        const isLongPress = !touch.dragging && ev.timeStamp - touch.startedAt >= LONG_PRESS_RIGHT_CLICK_MS;
        this.callbacks.onMouseMoved(x, y, isLongPress);

        if (touch.dragging) {
            this.callbacks.onMouseReleased(x, y, false);
            return;
        }
        if (touch.horizontal !== null || touch.vertical !== null) {
            if (touch.horizontal !== null) this.callbacks.onCameraKey(touch.horizontal, false);
            if (touch.vertical !== null) this.callbacks.onCameraKey(touch.vertical, false);
            return;
        }

        // Short tap (left click) or long press (right click), held across a 50 Hz game tick
        this.callbacks.onMousePressed(x, y, isLongPress);
        const timer = setTimeout(() => {
            this.releaseTap = null;
            this.callbacks.onMouseReleased(x, y, isLongPress);
        }, TAP_HOLD_MS);
        this.releaseTap = () => {
            clearTimeout(timer);
            this.releaseTap = null;
            this.callbacks.onMouseReleased(x, y, isLongPress);
        };
        this.callbacks.onTap?.(x, y, ev.clientX, ev.clientY);
    }

    private cancelTouch(): void {
        const touch = this.contact;
        if (touch === null) return;
        this.contact = null;
        if (touch.dragging) {
            this.callbacks.onMouseReleased(touch.pressX, touch.pressY, false);
        }
        if (touch.horizontal !== null) this.callbacks.onCameraKey(touch.horizontal, false);
        if (touch.vertical !== null) this.callbacks.onCameraKey(touch.vertical, false);
    }
}

// Copied by rs-lazarus from its std/src/web/mobile-keyboard.ts into the Old School RuneScape (rev
// 230) client (built 2025-03-31), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { canvasContentBounds } from './canvas-bounds';

export const enum MobileKeyboardMode {
    Auto = 0,
    Native = 1,
    Canvas = 2,
}

const enum KeyAction {
    Char = 0,
    Shift = 1,
    Backspace = 2,
    Enter = 3,
    PageSymbols1 = 4,
    PageSymbols2 = 5,
    PageAlpha = 6,
}

interface KeyDef {
    readonly label: string;
    readonly action: KeyAction;
    readonly charCode: number;
}

function charKey(ch: string): KeyDef {
    return { label: ch, action: KeyAction.Char, charCode: ch.charCodeAt(0) };
}

function specialKey(label: string, action: KeyAction, charCode = 0): KeyDef {
    return { label, action, charCode };
}

function buildPage(
    row0: string,
    row1: string,
    shiftLabel: string,
    shiftAction: KeyAction,
    row2: string,
    pageLabel: string,
    pageAction: KeyAction,
    leftPunct: string,
    rightPunct: string,
): readonly KeyDef[] {
    const keys: KeyDef[] = [];
    for (const ch of row0) keys.push(charKey(ch));
    while (keys.length < 10) keys.push(charKey(''));
    for (const ch of row1) keys.push(charKey(ch));
    while (keys.length < 19) keys.push(charKey(''));
    keys.push(specialKey(shiftLabel, shiftAction));
    for (const ch of row2) keys.push(charKey(ch));
    while (keys.length < 27) keys.push(charKey(''));
    keys.push(specialKey('Del', KeyAction.Backspace, 8));
    keys.push(specialKey(pageLabel, pageAction));
    keys.push(charKey(leftPunct));
    keys.push(charKey(' '));
    keys.push(charKey(rightPunct));
    keys.push(specialKey('Enter', KeyAction.Enter, 10));
    return keys;
}

// 4-page layout matching RS2 mobile keyboard (lowercase, uppercase, digits/symbols 1, symbols 2)
const KEYBOARD_PAGES: readonly (readonly KeyDef[])[] = [
    buildPage('qwertyuiop', 'asdfghjkl', 'Shift', KeyAction.Shift, 'zxcvbnm', '123', KeyAction.PageSymbols1, ',', '.'),
    buildPage('QWERTYUIOP', 'ASDFGHJKL', 'Shift', KeyAction.Shift, 'ZXCVBNM', '123', KeyAction.PageSymbols1, ',', '.'),
    buildPage('1234567890', '!"$%_&*()', '1/2', KeyAction.PageSymbols2, '@=<>~;:', 'abc', KeyAction.PageAlpha, '#', '?'),
    buildPage("£^[]{}'-+/", '\\|', '2/2', KeyAction.PageSymbols1, '', 'abc', KeyAction.PageAlpha, '', ''),
];

interface KeyBox {
    readonly x: number;
    readonly y: number;
    readonly width: number;
}

const KEY_BOXES: readonly KeyBox[] = KEYBOARD_PAGES[0].map((_, i) => {
    const row = i < 10 ? 0 : i < 19 ? 1 : i < 28 ? 2 : 3;
    const col = i - (row === 0 ? 0 : row === 1 ? 10 : row === 2 ? 19 : 28);
    const xOffset = row === 1 ? 0.5 : i > 30 ? 5 : 0;
    return {
        x: 5 + (col + xOffset) * 50,
        y: 5 + row * 30,
        width: i === 30 ? 300 : 50,
    };
});

export interface MobileKeyboardCallbacks {
    onTypeKey(keyCode: number, keyChar: number): void;
    onKeyDown(ev: KeyboardEvent): void;
    onKeyUp(ev: KeyboardEvent): void;
}

function readStoredMode(): MobileKeyboardMode {
    try {
        const raw = localStorage.getItem('mobileKeyboardMode');
        if (raw === 'canvas') return MobileKeyboardMode.Canvas;
        if (raw === 'native') return MobileKeyboardMode.Native;
    } catch {
        // Embedded/sandboxed contexts may block localStorage.
    }
    return MobileKeyboardMode.Auto;
}

const TOGGLE_SIZE = 52;
const TOGGLE_INSET = 8;
const TOGGLE_POSITION_KEY = 'mobileKeyboardPosition';

function readTogglePosition(): { x: number; y: number } | undefined {
    try {
        const saved = JSON.parse(localStorage.getItem(TOGGLE_POSITION_KEY) ?? 'null');
        if (Array.isArray(saved) && saved.length === 2 &&
            saved.every(value => typeof value === 'number' && value >= 0 && value <= 1)) {
            return { x: saved[0], y: saved[1] };
        }
    } catch {
        // Storage can be unavailable in an embedded page.
    }
    return undefined;
}

/** The button's travel along one axis of the visible viewport, in CSS pixels. */
function toggleRange(viewStart: number, viewSize: number, scale: number) {
    const space = Math.max(0, viewSize - TOGGLE_SIZE / scale);
    const inset = Math.min(TOGGLE_INSET / scale, space / 2);
    return { start: viewStart + inset, travel: space - 2 * inset };
}

function keyStringToJvm(key: string): { keyCode: number; keyChar: number } | null {
    if (key.length === 1) {
        const ch = key.charCodeAt(0);
        const upper = key.toUpperCase().charCodeAt(0);
        return { keyCode: upper, keyChar: ch };
    }
    if (key === 'Backspace') return { keyCode: 8, keyChar: 8 };
    if (key === 'Delete') return { keyCode: 127, keyChar: 127 };
    if (key === 'Enter') return { keyCode: 10, keyChar: 10 };
    if (key === 'Tab') return { keyCode: 9, keyChar: 9 };
    return null;
}

/**
 * Dual-mode mobile keyboard (native soft keyboard via hidden `<input>` or draggable floating
 * `<canvas>` overlay in fullscreen), completely independent of any specific RS2 revision.
 */
export class MobileKeyboard {
    private element: HTMLCanvasElement | HTMLInputElement | null = null;
    private listeners: AbortController | null = null;
    private toggleBtn: HTMLButtonElement | null = null;
    private toggleListeners: AbortController | null = null;
    private togglePosition?: { x: number; y: number };
    private modeOverride: MobileKeyboardMode = MobileKeyboardMode.Auto;

    constructor(
        private readonly gameCanvas: HTMLCanvasElement,
        private readonly callbacks: MobileKeyboardCallbacks,
    ) {
    }

    get displayed(): boolean {
        if (this.element === null) {
            return false;
        }
        if (typeof HTMLInputElement !== 'undefined' && this.element instanceof HTMLInputElement) {
            return typeof document !== 'undefined' && this.element === document.activeElement;
        }
        return true;
    }

    setMode(mode: MobileKeyboardMode): void {
        this.modeOverride = mode;
    }

    /** Shows an unobtrusive floating keyboard toggle button for touch users. */
    showToggleButton(): void {
        if (typeof document === 'undefined' || typeof window === 'undefined') {
            return;
        }
        if (this.toggleBtn !== null) {
            return;
        }

        const btn = document.createElement('button');
        this.toggleBtn = btn;
        btn.type = 'button';
        btn.textContent = '\u2328';
        btn.title = 'Tap to toggle the keyboard or drag to move';
        btn.setAttribute('aria-label', 'Toggle mobile keyboard');
        btn.style.cssText =
            `position:fixed;left:0;top:0;transform-origin:0 0;z-index:2147483646;box-sizing:border-box;width:${TOGGLE_SIZE}px;height:${TOGGLE_SIZE}px;border-radius:10px;` +
            'border:1px solid rgba(255,255,255,0.28);background:rgba(16,16,20,0.72);color:#f1f5f9;' +
            'font-size:24px;line-height:1;display:flex;align-items:center;justify-content:center;' +
            'cursor:pointer;touch-action:pinch-zoom;user-select:none;-webkit-user-select:none;-webkit-touch-callout:none;' +
            'backdrop-filter:blur(4px);padding:0;';

        const ac = new AbortController();
        this.toggleListeners = ac;

        const { signal } = ac;
        const view = window.visualViewport;
        this.togglePosition ??= readTogglePosition();
        let fixedLeft = 0;
        let fixedTop = 0;
        let scale = 1;
        const place = (left?: number, top?: number): void => {
            scale = view?.scale || 1;
            const x = toggleRange(view?.offsetLeft ?? 0, view?.width ?? window.innerWidth, scale);
            const y = toggleRange(view?.offsetTop ?? 0, view?.height ?? window.innerHeight, scale);
            if (!this.togglePosition) {
                // Both rectangles use client coordinates. Their difference places the default beside
                // the canvas even in Safari, where a panned viewport shifts the client origin.
                const bounds = canvasContentBounds(this.gameCanvas);
                const origin = btn.getBoundingClientRect();
                this.togglePosition = { x: 1, y: 1 };
                if (bounds.width > 0 && bounds.height > 0) {
                    left = bounds.left - origin.left + bounds.width - (TOGGLE_SIZE + TOGGLE_INSET) / scale;
                    top = bounds.top - origin.top + bounds.height - (TOGGLE_SIZE + TOGGLE_INSET) / scale;
                }
            }
            const pos = this.togglePosition;
            if (left !== undefined && x.travel > 0) pos.x = Math.min(1, Math.max(0, (left - x.start) / x.travel));
            if (top !== undefined && y.travel > 0) pos.y = Math.min(1, Math.max(0, (top - y.start) / y.travel));
            fixedLeft = x.start + pos.x * x.travel;
            fixedTop = y.start + pos.y * y.travel;
            btn.style.transform = `translate(${fixedLeft}px, ${fixedTop}px) scale(${1 / scale})`;
            if (typeof HTMLInputElement !== 'undefined' && this.element instanceof HTMLInputElement) {
                this.element.style.left = `${fixedLeft + TOGGLE_SIZE / (2 * scale)}px`;
                this.element.style.top = `${fixedTop + TOGGLE_SIZE / (2 * scale)}px`;
            }
        };

        let contact: {
            id: number; x: number; y: number; left: number; top: number;
            originalPosition: { x: number; y: number };
        } | null = null;
        let dragged = false;
        const interrupt = (): void => {
            if (!contact) return;
            this.togglePosition = contact.originalPosition;
            contact = null;
            dragged = true;
        };
        const move = (ev: PointerEvent): void => {
            if (contact?.id !== ev.pointerId) return;
            ev.stopPropagation();
            const dx = ev.clientX - contact.x;
            const dy = ev.clientY - contact.y;
            if (!dragged && Math.hypot(dx, dy) * scale <= 8) return;
            dragged = true;
            place(contact.left + dx, contact.top + dy);
        };
        btn.addEventListener('pointerdown', ev => {
            if (contact || !ev.isPrimary || ev.button !== 0 || !this.togglePosition) return;
            ev.stopPropagation();
            ev.preventDefault(); // Keep an open native text field focused while moving its button.
            contact = {
                id: ev.pointerId, x: ev.clientX, y: ev.clientY,
                left: fixedLeft, top: fixedTop,
                originalPosition: { ...this.togglePosition },
            };
            dragged = false;
            btn.setPointerCapture(ev.pointerId);
        }, { signal });
        btn.addEventListener('pointermove', move, { signal });
        btn.addEventListener('pointerup', ev => {
            if (contact?.id !== ev.pointerId) return;
            move(ev);
            contact = null;
            if (dragged && this.togglePosition) {
                try {
                    localStorage.setItem(TOGGLE_POSITION_KEY, JSON.stringify([this.togglePosition.x, this.togglePosition.y]));
                } catch {
                    // The position still lasts for this session.
                }
            }
        }, { signal });
        const cancel = (ev: PointerEvent): void => {
            if (contact?.id !== ev.pointerId) return;
            interrupt();
            place();
        };
        btn.addEventListener('pointercancel', cancel, { signal });
        btn.addEventListener('lostpointercapture', cancel, { signal });
        window.addEventListener('pointerdown', ev => {
            if (contact && ev.pointerType === 'touch' && !ev.isPrimary) {
                interrupt();
                place();
            }
        }, { capture: true, passive: true, signal });
        btn.addEventListener('click', ev => {
            ev.stopPropagation();
            if (ev.detail === 0 || !dragged) {
                const half = TOGGLE_SIZE / (2 * scale);
                this.toggle(fixedLeft + half, fixedTop + half);
            }
        }, { signal });

        const reposition = (): void => {
            // A pinch or rotation interrupts the drag before the pointer's coordinate system changes.
            interrupt();
            place();
        };
        window.addEventListener('resize', reposition, { passive: true, signal });
        window.screen?.orientation?.addEventListener('change', reposition, { signal });
        view?.addEventListener('resize', reposition, { passive: true, signal });
        view?.addEventListener('scroll', reposition, { passive: true, signal });
        document.body.append(btn);
        place();
    }

    hideToggleButton(): void {
        if (this.toggleBtn === null) {
            return;
        }
        this.toggleListeners?.abort();
        this.toggleListeners = null;
        this.toggleBtn.remove();
        this.toggleBtn = null;
    }

    toggle(clientX?: number, clientY?: number): void {
        if (this.displayed) {
            this.hide();
        } else {
            this.show(clientX, clientY);
        }
    }

    show(clientX?: number, clientY?: number, password = false): void {
        if (typeof document === 'undefined' || typeof window === 'undefined') {
            return;
        }
        const mode = this.modeOverride !== MobileKeyboardMode.Auto ? this.modeOverride : readStoredMode();
        const useCanvas =
            mode === MobileKeyboardMode.Canvas ||
            (mode !== MobileKeyboardMode.Native && document.fullscreenElement !== null);

        if (useCanvas && typeof HTMLCanvasElement !== 'undefined' && this.element instanceof HTMLCanvasElement) {
            return;
        }
        if (!useCanvas && typeof HTMLInputElement !== 'undefined' && this.element instanceof HTMLInputElement) {
            this.element.type = password ? 'password' : 'text';
            this.element.setAttribute('aria-label', password ? 'Game password' : 'Game text input');
            this.element.focus({ preventScroll: true });
            return;
        }

        this.hide();
        this.listeners = new AbortController();
        if (useCanvas) {
            this.showCanvas(this.listeners.signal);
        } else {
            this.showNative(this.listeners.signal, clientX, clientY, password);
        }
    }

    hide(): void {
        if (this.element === null) {
            return;
        }
        this.listeners?.abort();
        this.listeners = null;
        const focused = typeof document !== 'undefined' && this.element === document.activeElement;
        this.element.remove();
        this.element = null;
        if (focused && this.gameCanvas.isConnected) {
            this.gameCanvas.focus({ preventScroll: true });
        }
    }

    destroy(): void {
        this.hide();
        this.hideToggleButton();
    }

    private emitStringKey(key: string): void {
        const mapped = keyStringToJvm(key);
        if (mapped !== null) {
            this.callbacks.onTypeKey(mapped.keyCode, mapped.keyChar);
        }
    }

    private showNative(signal: AbortSignal, clientX?: number, clientY?: number, password = false): void {
        const input = document.createElement('input');
        this.element = input;
        input.type = password ? 'password' : 'text';
        input.tabIndex = -1;
        input.setAttribute('aria-label', password ? 'Game password' : 'Game text input');
        input.autocomplete = 'off';
        input.autocapitalize = 'off';
        input.setAttribute('autocorrect', 'off');
        input.spellcheck = false;
        input.style.cssText =
            'position:fixed;width:1px;height:1px;padding:0;border:0;font-size:16px;opacity:0;pointer-events:none';
        input.style.left = `${clientX ?? 0}px`;
        input.style.top = `${clientY ?? 0}px`;

        // Zero-width sentinel lets mobile IMEs deliver Backspace even when the input is logically empty.
        const sentinel = '\u200b';
        input.value = sentinel;
        const reset = (): void => {
            input.value = sentinel;
            try {
                input.setSelectionRange(1, 1);
            } catch {
                // Ignore selection errors on unsupported input types.
            }
        };

        let composing = false;
        const commit = (): void => {
            const text = input.value.replace(sentinel, '');
            for (const ch of text) {
                this.emitStringKey(ch);
            }
            reset();
        };

        const held = new Set<string>();
        input.addEventListener(
            'keydown',
            (ev) => {
                if (
                    composing ||
                    ev.isComposing ||
                    ev.key === 'Unidentified' ||
                    ev.key === 'Process' ||
                    ev.key === 'Dead'
                ) {
                    return;
                }
                // Both the iOS keyboard and a hardware keyboard can send a printable keydown
                // followed by an input event. The text field delivers the committed character.
                if (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
                    return;
                }
                const editKey = ev.key === 'Enter' || ev.key === 'Backspace' || ev.key === 'Delete';
                if (ev.keyCode === 229 && !editKey) {
                    return;
                }
                if (editKey) ev.preventDefault();
                held.add(ev.code || ev.key);
                this.callbacks.onKeyDown(ev);
            },
            { signal },
        );
        input.addEventListener(
            'keyup',
            (ev) => {
                ev.stopPropagation();
                if (held.delete(ev.code || ev.key)) {
                    this.callbacks.onKeyUp(ev);
                }
            },
            { signal },
        );
        input.addEventListener(
            'compositionstart',
            () => {
                composing = true;
            },
            { signal },
        );
        input.addEventListener(
            'compositionend',
            () => {
                composing = false;
                window.setTimeout(() => {
                    if (!signal.aborted && !composing && input.value !== sentinel) {
                        commit();
                    }
                }, 0);
            },
            { signal },
        );
        input.addEventListener(
            'input',
            (ev) => {
                if (composing || (ev as InputEvent).isComposing) {
                    return;
                }
                const inputType = (ev as InputEvent).inputType;
                if (inputType === 'deleteContentBackward' || inputType === 'deleteContentForward') {
                    this.emitStringKey(inputType === 'deleteContentBackward' ? 'Backspace' : 'Delete');
                    reset();
                } else if (inputType === 'insertLineBreak' || inputType === 'insertParagraph') {
                    this.emitStringKey('Enter');
                    reset();
                } else {
                    commit();
                }
            },
            { signal },
        );
        input.addEventListener(
            'blur',
            () => {
                if (!signal.aborted) {
                    this.hide();
                }
            },
            { signal },
        );

        document.body.append(input);
        input.focus({ preventScroll: true });
        reset();
    }

    private showCanvas(signal: AbortSignal): void {
        const overlay = document.createElement('canvas');
        this.element = overlay;
        overlay.width = 510;
        overlay.height = 130;
        overlay.setAttribute('aria-label', 'Game keyboard');
        overlay.style.cssText =
            'position:fixed;z-index:2147483647;touch-action:none;user-select:none;-webkit-user-select:none';
        document.body.append(overlay);

        const ctx = overlay.getContext('2d');
        if (ctx === null) {
            this.hide();
            return;
        }

        let page = 0;
        let highlight = -1;
        let posX: number | undefined;
        let posY: number | undefined;

        const place = (): void => {
            const bounds = canvasContentBounds(this.gameCanvas);
            const left = Math.max(0, bounds.left);
            const top = Math.max(0, bounds.top);
            const right = Math.min(window.innerWidth, bounds.left + bounds.width);
            const bottom = Math.min(window.innerHeight, bounds.top + bounds.height);
            const scale = Math.max(0, Math.min(1, (right - left) / overlay.width, (bottom - top) / overlay.height));
            const scaledW = overlay.width * scale;
            const scaledH = overlay.height * scale;
            posX = Math.max(left, Math.min(posX ?? left + (right - left - scaledW) * 0.5, right - scaledW));
            posY = Math.max(top, Math.min(posY ?? bottom - scaledH, bottom - scaledH));
            overlay.style.left = `${posX}px`;
            overlay.style.top = `${posY}px`;
            overlay.style.width = `${scaledW}px`;
            overlay.style.height = `${scaledH}px`;
        };

        const draw = (): void => {
            ctx.clearRect(0, 0, overlay.width, overlay.height);
            ctx.fillStyle = '#dadde2';
            ctx.beginPath();
            ctx.roundRect(0, 0, overlay.width, overlay.height, 5);
            ctx.fill();
            ctx.textAlign = 'center';
            ctx.textBaseline = 'middle';
            const keys = KEYBOARD_PAGES[page];
            for (let i = 0; i < KEY_BOXES.length; i++) {
                const box = KEY_BOXES[i];
                const keyDef = keys[i];
                ctx.fillStyle = i === highlight ? '#a6a6a6' : keyDef.label.length > 1 ? '#a9afba' : '#c8cdd1';
                ctx.beginPath();
                ctx.roundRect(box.x + 2, box.y + 2, box.width - 2, 28, 5);
                ctx.fill();
                ctx.fillStyle = '#000';
                ctx.font = `${keyDef.label.length > 1 ? '14px' : '16px'} system-ui, sans-serif`;
                ctx.fillText(keyDef.label, box.x + box.width * 0.5, box.y + 17);
            }
        };

        const keyAt = (ev: PointerEvent): number => {
            const rect = overlay.getBoundingClientRect();
            const px = ((ev.clientX - rect.left) * overlay.width) / (rect.width || overlay.width);
            const py = ((ev.clientY - rect.top) * overlay.height) / (rect.height || overlay.height);
            for (let i = 0; i < KEY_BOXES.length; i++) {
                const b = KEY_BOXES[i];
                if (px >= b.x && px < b.x + b.width && py >= b.y && py < b.y + 30) {
                    return i;
                }
            }
            return -1;
        };

        let pointerId: number | null = null;
        let startX = 0;
        let startY = 0;
        let dragOriginX = 0;
        let dragOriginY = 0;
        let dragged = false;

        overlay.addEventListener(
            'pointerdown',
            (ev) => {
                ev.preventDefault();
                ev.stopPropagation();
                if (pointerId !== null) {
                    return;
                }
                pointerId = ev.pointerId;
                overlay.setPointerCapture(pointerId);
                startX = ev.clientX;
                startY = ev.clientY;
                dragOriginX = posX ?? 0;
                dragOriginY = posY ?? 0;
                dragged = false;
                highlight = keyAt(ev);
                draw();
            },
            { signal },
        );
        overlay.addEventListener(
            'pointermove',
            (ev) => {
                if (ev.pointerId !== pointerId) {
                    return;
                }
                const dx = ev.clientX - startX;
                const dy = ev.clientY - startY;
                if (!dragged && Math.max(Math.abs(dx), Math.abs(dy)) <= 5) {
                    return;
                }
                dragged = true;
                highlight = -1;
                posX = dragOriginX + dx;
                posY = dragOriginY + dy;
                place();
                draw();
            },
            { signal },
        );
        overlay.addEventListener(
            'pointerup',
            (ev) => {
                ev.stopPropagation();
                if (ev.pointerId !== pointerId) {
                    return;
                }
                const index = keyAt(ev);
                if (!dragged && index >= 0 && index === highlight) {
                    const keyDef = KEYBOARD_PAGES[page][index];
                    switch (keyDef.action) {
                        case KeyAction.Shift:
                            page = page === 0 ? 1 : 0;
                            break;
                        case KeyAction.PageSymbols1:
                            page = 2;
                            break;
                        case KeyAction.PageSymbols2:
                            page = 3;
                            break;
                        case KeyAction.PageAlpha:
                            page = 0;
                            break;
                        case KeyAction.Backspace:
                            this.callbacks.onTypeKey(8, 8);
                            break;
                        case KeyAction.Enter:
                            this.callbacks.onTypeKey(10, 10);
                            break;
                        case KeyAction.Char:
                            if (keyDef.label.length === 1) {
                                this.emitStringKey(keyDef.label);
                            }
                            break;
                    }
                }
                pointerId = null;
                highlight = -1;
                draw();
            },
            { signal },
        );
        overlay.addEventListener(
            'lostpointercapture',
            (ev) => {
                if (ev.pointerId !== pointerId) {
                    return;
                }
                pointerId = null;
                highlight = -1;
                draw();
            },
            { signal },
        );
        overlay.addEventListener('contextmenu', (ev) => ev.preventDefault(), { signal });
        window.addEventListener('resize', place, { passive: true, signal });
        place();
        draw();
    }
}

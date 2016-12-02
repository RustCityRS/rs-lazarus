// Copied by rs-lazarus from its std/src/java/awt/Event.ts into the Old School RuneScape (rev 128)
// client (built 2016-12-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.awt.Event: the Java 1.0 event that Component.handleEvent and its mouseDown, keyDown, ...
// helpers receive when a component registers no 1.1 listeners.
export class Event {
    // java.awt.Event.SHIFT_MASK:I
    static readonly SHIFT_MASK = 1;
    // java.awt.Event.CTRL_MASK:I
    static readonly CTRL_MASK = 2;
    // java.awt.Event.META_MASK:I (also the right mouse button)
    static readonly META_MASK = 4;
    // java.awt.Event.ALT_MASK:I (also the middle mouse button)
    static readonly ALT_MASK = 8;

    // java.awt.Event.HOME:I
    static readonly HOME = 1000;
    // java.awt.Event.END:I
    static readonly END = 1001;
    // java.awt.Event.PGUP:I
    static readonly PGUP = 1002;
    // java.awt.Event.PGDN:I
    static readonly PGDN = 1003;
    // java.awt.Event.UP:I
    static readonly UP = 1004;
    // java.awt.Event.DOWN:I
    static readonly DOWN = 1005;
    // java.awt.Event.LEFT:I
    static readonly LEFT = 1006;
    // java.awt.Event.RIGHT:I
    static readonly RIGHT = 1007;
    // java.awt.Event.F1:I (F2 to F12 follow)
    static readonly F1 = 1008;
    // java.awt.Event.PRINT_SCREEN:I
    static readonly PRINT_SCREEN = 1020;
    // java.awt.Event.SCROLL_LOCK:I
    static readonly SCROLL_LOCK = 1021;
    // java.awt.Event.CAPS_LOCK:I
    static readonly CAPS_LOCK = 1022;
    // java.awt.Event.NUM_LOCK:I
    static readonly NUM_LOCK = 1023;
    // java.awt.Event.PAUSE:I
    static readonly PAUSE = 1024;
    // java.awt.Event.INSERT:I
    static readonly INSERT = 1025;
    // java.awt.Event.ENTER:I
    static readonly ENTER = 10;
    // java.awt.Event.BACK_SPACE:I
    static readonly BACK_SPACE = 8;
    // java.awt.Event.TAB:I
    static readonly TAB = 9;
    // java.awt.Event.ESCAPE:I
    static readonly ESCAPE = 27;
    // java.awt.Event.DELETE:I
    static readonly DELETE = 127;

    // java.awt.Event.WINDOW_DESTROY:I
    static readonly WINDOW_DESTROY = 201;
    // java.awt.Event.WINDOW_EXPOSE:I
    static readonly WINDOW_EXPOSE = 202;
    // java.awt.Event.WINDOW_ICONIFY:I
    static readonly WINDOW_ICONIFY = 203;
    // java.awt.Event.WINDOW_DEICONIFY:I
    static readonly WINDOW_DEICONIFY = 204;
    // java.awt.Event.WINDOW_MOVED:I
    static readonly WINDOW_MOVED = 205;
    // java.awt.Event.KEY_PRESS:I
    static readonly KEY_PRESS = 401;
    // java.awt.Event.KEY_RELEASE:I
    static readonly KEY_RELEASE = 402;
    // java.awt.Event.KEY_ACTION:I
    static readonly KEY_ACTION = 403;
    // java.awt.Event.KEY_ACTION_RELEASE:I
    static readonly KEY_ACTION_RELEASE = 404;
    // java.awt.Event.MOUSE_DOWN:I
    static readonly MOUSE_DOWN = 501;
    // java.awt.Event.MOUSE_UP:I
    static readonly MOUSE_UP = 502;
    // java.awt.Event.MOUSE_MOVE:I
    static readonly MOUSE_MOVE = 503;
    // java.awt.Event.MOUSE_ENTER:I
    static readonly MOUSE_ENTER = 504;
    // java.awt.Event.MOUSE_EXIT:I
    static readonly MOUSE_EXIT = 505;
    // java.awt.Event.MOUSE_DRAG:I
    static readonly MOUSE_DRAG = 506;
    // java.awt.Event.ACTION_EVENT:I
    static readonly ACTION_EVENT = 1001;
    // java.awt.Event.GOT_FOCUS:I
    static readonly GOT_FOCUS = 1004;
    // java.awt.Event.LOST_FOCUS:I
    static readonly LOST_FOCUS = 1005;

    // java.awt.Event.target:Ljava/lang/Object;
    target: unknown;
    // java.awt.Event.when:J
    when: bigint;
    // java.awt.Event.id:I
    id: number;
    // java.awt.Event.x:I
    x: number;
    // java.awt.Event.y:I
    y: number;
    // java.awt.Event.key:I
    key: number;
    // java.awt.Event.modifiers:I
    modifiers: number;
    // java.awt.Event.clickCount:I
    clickCount = 0;
    // java.awt.Event.arg:Ljava/lang/Object;
    arg: unknown;
    // java.awt.Event.evt:Ljava/awt/Event;
    evt: Event | null = null;

    // java.awt.Event.<init>(Ljava/lang/Object;JIIIIILjava/lang/Object;)V
    // java.awt.Event.<init>(Ljava/lang/Object;JIIIII)V
    constructor(
        target: unknown,
        when: bigint,
        id: number,
        x: number,
        y: number,
        key: number,
        modifiers: number,
        arg?: unknown,
    );
    // java.awt.Event.<init>(Ljava/lang/Object;ILjava/lang/Object;)V
    constructor(target: unknown, id: number, arg: unknown);
    constructor(
        target: unknown,
        whenOrId: bigint | number,
        idOrArg: unknown,
        x = 0,
        y = 0,
        key = 0,
        modifiers = 0,
        arg: unknown = null,
    ) {
        this.target = target;
        if (typeof whenOrId === 'bigint') {
            this.when = whenOrId;
            this.id = (idOrArg as number) | 0;
            this.arg = arg;
        } else {
            this.when = 0n;
            this.id = whenOrId | 0;
            this.arg = idOrArg;
        }
        this.x = x | 0;
        this.y = y | 0;
        this.key = key | 0;
        this.modifiers = modifiers | 0;
    }

    // java.awt.Event.translate(II)V
    translate(dx: number, dy: number): void {
        this.x = (this.x + dx) | 0;
        this.y = (this.y + dy) | 0;
    }

    // java.awt.Event.shiftDown()Z
    shiftDown(): boolean {
        return (this.modifiers & Event.SHIFT_MASK) !== 0;
    }

    // java.awt.Event.controlDown()Z
    controlDown(): boolean {
        return (this.modifiers & Event.CTRL_MASK) !== 0;
    }

    // java.awt.Event.metaDown()Z
    metaDown(): boolean {
        return (this.modifiers & Event.META_MASK) !== 0;
    }

    // java.lang.Object.toString()Ljava/lang/String;
    toString(): string {
        return `java.awt.Event[id=${this.id},x=${this.x},y=${this.y},key=${this.key},modifiers=${this.modifiers}]`;
    }
}

/**
 * The Java 1.0 key for a pressed or released key (KeyEvent.getOldEventKey): its character, or
 * for a key without one, the action key. 0 means the key has no 1.0 event (Shift, Control, ...).
 * The page reports keys without a character by their DOM key code.
 */
export function oldEventKey(keyCode: number, keyChar: number): number {
    if (keyChar !== 0xffff) {
        return keyChar & 0xffff;
    }
    switch (keyCode) {
        case 36: return Event.HOME;
        case 35: return Event.END;
        case 33: return Event.PGUP;
        case 34: return Event.PGDN;
        case 38: return Event.UP;
        case 40: return Event.DOWN;
        case 37: return Event.LEFT;
        case 39: return Event.RIGHT;
        case 44: case 154: return Event.PRINT_SCREEN;
        case 145: return Event.SCROLL_LOCK;
        case 20: return Event.CAPS_LOCK;
        case 144: return Event.NUM_LOCK;
        case 19: return Event.PAUSE;
        case 45: case 155: return Event.INSERT;
    }
    if (keyCode >= 112 && keyCode <= 123) {
        return Event.F1 + keyCode - 112;
    }
    return 0;
}

/** Whether a 1.0 key is an action key: KEY_ACTION and KEY_ACTION_RELEASE carry it. */
export function isOldActionKey(key: number): boolean {
    return key >= Event.HOME && key <= Event.INSERT;
}

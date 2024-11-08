// Copied by rs-lazarus from its std/src/java/awt/Component.ts into the Old School RuneScape (rev
// 227) client (built 2024-11-08), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { MouseInputKind } from '../../web/touch-surface';
import { notifyCanvasResized } from '../../web/awt-host';
import { applyCanvasCursor } from '../../web/canvas-cursor';
import { PageMessage, pageLink, setInputTarget } from '../../web/page-link';
import { KeyInputKind, AwtInputType, attachPageInput, canvasInput, type AwtInput } from '../../web/page-input';
import { ProducedImage } from '../../web/produced-image';
import type { Color } from './Color';
import type { Container } from './Container';
import type { Cursor } from './Cursor';
import type { Dimension } from './Dimension';
import { Event, isOldActionKey, oldEventKey } from './Event';
import { FocusEvent } from './event/FocusEvent';
import type { FocusListener } from './event/FocusListener';
import { KeyEvent } from './event/KeyEvent';
import type { KeyListener } from './event/KeyListener';
import { MouseEvent } from './event/MouseEvent';
import type { MouseListener } from './event/MouseListener';
import type { MouseMotionListener } from './event/MouseMotionListener';
import { MouseWheelEvent } from './event/MouseWheelEvent';
import type { MouseWheelListener } from './event/MouseWheelListener';
import type { Font } from './Font';
import { FontMetrics } from './FontMetrics';
import type { Graphics } from './Graphics';
import { Graphics2D } from './Graphics2D';
import { Image } from './Image';
import type { ImageObserver } from './image/ImageObserver';
import type { ImageProducer } from './image/ImageProducer';
import type { ComponentPeer } from './peer/ComponentPeer';
import { Point } from './Point';
import { Toolkit } from './Toolkit';

/** Whether `canvas` is an element of the page (not an OffscreenCanvas in a worker). */
function isPageCanvas(canvas: HTMLCanvasElement): boolean {
    return typeof HTMLCanvasElement !== 'undefined' && canvas instanceof HTMLCanvasElement;
}

/** Per shared canvas, the component whose cursor it shows now. */
const cursorShownBy = new WeakMap<HTMLCanvasElement, Component>();

/** Shows `cursor` (null: the default) on `canvas`, or has the page show it for a worker's canvas. */
function presentCursor(canvas: HTMLCanvasElement, cursor: Cursor | null): void {
    if (isPageCanvas(canvas)) applyCanvasCursor(canvas, cursor);
    else
        pageLink()?.post({
            t: PageMessage.Cursor,
            cursor: cursor === null ? null : { name: cursor.name, css: cursor.$css, image: cursor.$image },
        });
}

// java.awt.Component
export class Component implements ImageObserver {
    // java.awt.Component.LOCK:Ljava/lang/Object;
    private static readonly TREE_LOCK: object = {};
    private static readonly PEER: ComponentPeer = {};
    protected $canvas: HTMLCanvasElement | null = null;
    protected $ctx: CanvasRenderingContext2D | null = null;
    protected $graphics: Graphics = new Graphics2D(null);
    // java.awt.Component.width:I
    protected compWidth = 0;
    // `$`-named: a client subclass can declare its own x or y (RuneScape Classic's GameShell does).
    private $x = 0;
    private $y = 0;
    // java.awt.Component.height:I
    protected compHeight = 0;
    // java.awt.Component.visible:Z
    protected showing = true;
    // java.awt.Component.ignoreRepaint:Z
    protected ignoreRepaint = false;
    // java.awt.Component.parent:Ljava/awt/Container;
    parent: Container | null = null;

    private readonly keyListeners: KeyListener[] = [];
    private readonly mouseListeners: MouseListener[] = [];
    private readonly mouseMotionListeners: MouseMotionListener[] = [];
    private readonly mouseWheelListeners: MouseWheelListener[] = [];
    /** The cursor setCursor last asked for; null is the default. */
    private cursor: Cursor | null = null;
    private readonly focusListeners: FocusListener[] = [];
    /** stops the page's input listeners on the attached canvas */
    private detachInput: (() => void) | null = null;
    /**
     * Set once a 1.1 listener is added (AWT's newEventsOnly). Until then the component takes Java
     * 1.0 events through postEvent and handleEvent, as the oldest clients expect.
     */
    private newEventsOnly = false;

    // java.awt.Component.<init>()V
    $jdkInit(..._args: unknown[]): void {
    }

    /** The 2D context of the attached canvas, for native code presenting into it (sw3d). */
    $context2d(): CanvasRenderingContext2D | null {
        return this.$ctx;
    }

    /**
     * Draws on `canvas` and takes its input: the page's own input listeners for a page canvas, or
     * the input the page sends for a canvas a worker draws on (an OffscreenCanvas, typed as the
     * element it stands for).
     */
    attachCanvas(canvas: HTMLCanvasElement): void {
        this.detachInput?.();
        this.detachInput = null;

        this.$canvas = canvas;
        // Components share the page's canvas: only a component with a cursor of its own sets it.
        if (this.cursor !== null) {
            this.showCursor(this.cursor);
        }
        this.compWidth = canvas.width | 0;
        this.compHeight = canvas.height | 0;
        this.$ctx = canvas.getContext('2d') as CanvasRenderingContext2D | null;
        this.$graphics = new Graphics2D(this.$ctx);

        const { input, reset } = canvasInput(canvas, event => this.$input(event));
        if (isPageCanvas(canvas)) {
            const detach = attachPageInput(canvas, {
                input,
                wantsWheel: () => this.mouseWheelListeners.length > 0,
            });
            this.detachInput = () => {
                detach();
                reset();
            };
        } else {
            const target = { $input: input };
            setInputTarget(target);
            this.detachInput = () => {
                setInputTarget(null, target);
                reset();
            };
        }
    }

    /** Whether anything listens for the mouse wheel. */
    $wantsWheel(): boolean {
        return this.mouseWheelListeners.length > 0;
    }

    /** Hands one input event to this component's listeners. */
    $input(event: AwtInput): void {
        if (!this.newEventsOnly) {
            const old = this.$oldEvent(event);
            if (old !== null) {
                void this.postEvent(old);
            }
            return;
        }
        switch (event.k) {
            case AwtInputType.Mouse: {
                const me = new MouseEvent(event.x, event.y, event.button, event.modifiers);
                switch (event.kind) {
                    case MouseInputKind.Pressed:
                        for (const l of this.mouseListeners) {
                            l.mousePressed(me);
                        }
                        break;
                    case MouseInputKind.Released:
                        for (const l of this.mouseListeners) {
                            l.mouseReleased(me);
                        }
                        break;
                    case MouseInputKind.Moved:
                        for (const l of this.mouseMotionListeners) {
                            l.mouseMoved(me);
                        }
                        break;
                    case MouseInputKind.Dragged:
                        for (const l of this.mouseMotionListeners) {
                            l.mouseDragged(me);
                        }
                        break;
                    case MouseInputKind.Entered:
                        for (const l of this.mouseListeners) {
                            l.mouseEntered(me);
                        }
                        break;
                    case MouseInputKind.Exited:
                        for (const l of this.mouseListeners) {
                            l.mouseExited(me);
                        }
                        break;
                }
                return;
            }
            case AwtInputType.Key: {
                const ke = new KeyEvent(event.keyCode, event.keyChar, event.modifiers);
                switch (event.kind) {
                    case KeyInputKind.Pressed:
                        for (const l of this.keyListeners) {
                            l.keyPressed(ke);
                        }
                        break;
                    case KeyInputKind.Released:
                        for (const l of this.keyListeners) {
                            l.keyReleased(ke);
                        }
                        break;
                    case KeyInputKind.Typed:
                        for (const l of this.keyListeners) {
                            l.keyTyped(ke);
                        }
                        break;
                }
                return;
            }
            case AwtInputType.Wheel: {
                const mwe = new MouseWheelEvent(event.x, event.y, event.rotation);
                for (const l of this.mouseWheelListeners) {
                    l.mouseWheelMoved(mwe);
                }
                return;
            }
            case AwtInputType.Focus: {
                const fe = new FocusEvent();
                for (const l of this.focusListeners) {
                    if (event.gained) {
                        l.focusGained(fe);
                    } else {
                        l.focusLost(fe);
                    }
                }
                return;
            }
        }
    }

    /**
     * Stops drawing on the canvas and taking its input. `revealed` is the container this component
     * was removed from: in AWT the pointer is then over it, so the cursor this component showed
     * gives way to that container's. Clients recreate their canvas this way and take the new one to
     * start with the default cursor; on the shared page canvas the old one's cursor would stay.
     */
    detachCanvas(revealed: Component | null = null): void {
        this.detachInput?.();
        this.detachInput = null;
        const canvas = this.$canvas;
        if (canvas !== null && cursorShownBy.get(canvas) === this) {
            if (revealed !== null) {
                cursorShownBy.set(canvas, revealed);
            } else {
                cursorShownBy.delete(canvas);
            }
            presentCursor(canvas, revealed?.$effectiveCursor() ?? null);
        }
        this.$canvas = null;
        this.$ctx = null;
    }

    /** The cursor AWT shows over this component: its own, or else its parent's. */
    $effectiveCursor(): Cursor | null {
        return this.cursor ?? this.parent?.$effectiveCursor() ?? null;
    }

    // Applies the current java.awt.Component cursor to the page drawable.
    private showCursor(cursor: Cursor | null): void {
        const canvas = this.$canvas;
        if (canvas === null) {
            return;
        }
        cursorShownBy.set(canvas, this);
        presentCursor(canvas, cursor);
    }

    /** The Java 1.0 event for an input event (AWTEvent.convertToOld), or null if it has none. */
    private $oldEvent(event: AwtInput): Event | null {
        const when = BigInt(Date.now());
        switch (event.k) {
            case AwtInputType.Mouse: {
                let id: number;
                switch (event.kind) {
                    case MouseInputKind.Pressed: id = Event.MOUSE_DOWN; break;
                    case MouseInputKind.Released: id = Event.MOUSE_UP; break;
                    case MouseInputKind.Moved: id = Event.MOUSE_MOVE; break;
                    case MouseInputKind.Dragged: id = Event.MOUSE_DRAG; break;
                    case MouseInputKind.Entered: id = Event.MOUSE_ENTER; break;
                    case MouseInputKind.Exited: id = Event.MOUSE_EXIT; break;
                    default: return null;
                }
                const old = new Event(this, when, id, event.x, event.y, 0, event.modifiers & 0xf);
                if (id === Event.MOUSE_DOWN || id === Event.MOUSE_UP) {
                    old.clickCount = 1;
                }
                return old;
            }
            case AwtInputType.Key: {
                if (event.kind === KeyInputKind.Typed) {
                    return null;
                }
                const key = oldEventKey(event.keyCode, event.keyChar);
                if (key === 0) {
                    return null;
                }
                const pressed = event.kind === KeyInputKind.Pressed;
                const id = isOldActionKey(key)
                    ? (pressed ? Event.KEY_ACTION : Event.KEY_ACTION_RELEASE)
                    : (pressed ? Event.KEY_PRESS : Event.KEY_RELEASE);
                return new Event(this, when, id, 0, 0, key, event.modifiers & 0xf);
            }
            case AwtInputType.Focus:
                return new Event(this, event.gained ? Event.GOT_FOCUS : Event.LOST_FOCUS, null);
            default:
                return null;
        }
    }

    // java.awt.Component.postEvent(Ljava/awt/Event;)Z
    postEvent(e: Event | null): boolean | Promise<boolean> {
        const evt = e!;
        const passOn = (handled: boolean): boolean | Promise<boolean> => {
            const parent = this.parent;
            if (handled || parent === null) {
                return handled;
            }
            const { x, y } = evt;
            evt.translate(this.$x, this.$y);
            const restore = (up: boolean): boolean => {
                if (!up) {
                    evt.x = x;
                    evt.y = y;
                }
                return up;
            };
            const up = parent.postEvent(evt);
            return up instanceof Promise ? up.then(restore) : restore(up);
        };
        const handled = this.handleEvent(evt);
        return handled instanceof Promise ? handled.then(passOn) : passOn(handled);
    }

    // java.awt.Component.handleEvent(Ljava/awt/Event;)Z
    handleEvent(evt: Event | null): boolean | Promise<boolean> {
        const e = evt!;
        switch (e.id) {
            case Event.MOUSE_ENTER:
                return this.mouseEnter(e, e.x, e.y);
            case Event.MOUSE_EXIT:
                return this.mouseExit(e, e.x, e.y);
            case Event.MOUSE_MOVE:
                return this.mouseMove(e, e.x, e.y);
            case Event.MOUSE_DOWN:
                return this.mouseDown(e, e.x, e.y);
            case Event.MOUSE_DRAG:
                return this.mouseDrag(e, e.x, e.y);
            case Event.MOUSE_UP:
                return this.mouseUp(e, e.x, e.y);
            case Event.KEY_PRESS:
            case Event.KEY_ACTION:
                return this.keyDown(e, e.key);
            case Event.KEY_RELEASE:
            case Event.KEY_ACTION_RELEASE:
                return this.keyUp(e, e.key);
            case Event.ACTION_EVENT:
                return this.action(e, e.arg);
            case Event.GOT_FOCUS:
                return this.gotFocus(e, e.arg);
            case Event.LOST_FOCUS:
                return this.lostFocus(e, e.arg);
        }
        return false;
    }

    // java.awt.Component.mouseDown(Ljava/awt/Event;II)Z
    mouseDown(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.mouseDrag(Ljava/awt/Event;II)Z
    mouseDrag(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.mouseUp(Ljava/awt/Event;II)Z
    mouseUp(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.mouseMove(Ljava/awt/Event;II)Z
    mouseMove(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.mouseEnter(Ljava/awt/Event;II)Z
    mouseEnter(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.mouseExit(Ljava/awt/Event;II)Z
    mouseExit(_evt: Event | null, _x: number, _y: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.keyDown(Ljava/awt/Event;I)Z
    keyDown(_evt: Event | null, _key: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.keyUp(Ljava/awt/Event;I)Z
    keyUp(_evt: Event | null, _key: number): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.action(Ljava/awt/Event;Ljava/lang/Object;)Z
    action(_evt: Event | null, _what: unknown): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.gotFocus(Ljava/awt/Event;Ljava/lang/Object;)Z
    gotFocus(_evt: Event | null, _what: unknown): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.lostFocus(Ljava/awt/Event;Ljava/lang/Object;)Z
    lostFocus(_evt: Event | null, _what: unknown): boolean | Promise<boolean> {
        return false;
    }

    // java.awt.Component.getParent()Ljava/awt/Container;
    getParent(): Container | null {
        return this.parent;
    }

    // java.awt.Component.getLocation()Ljava/awt/Point;
    getLocation(): Point {
        return new Point(this.$x, this.$y);
    }

    // java.awt.Component.getLocationOnScreen()Ljava/awt/Point;
    getLocationOnScreen(): Point {
        return new Point(0, 0);
    }

    // java.awt.Component.requestFocus()V
    requestFocus(): void {
        const canvas = this.$canvas;
        if (canvas === null) {
            return;
        }
        if (isPageCanvas(canvas)) {
            canvas.focus();
        } else {
            pageLink()?.post({ t: PageMessage.Focus });
        }
    }

    /** Internal helper used when browser fullscreen exits (e.g. Escape) so clients revert cleanly. */
    $dispatchFocusLost(): void {
        const fe = new FocusEvent();
        for (const l of this.focusListeners) {
            l.focusLost(fe);
        }
    }

    /** Internal helper to update component logical bounds without resizing the backing DOM canvas. */
    $setLogicalSize(width: number, height: number): void {
        this.compWidth = width | 0;
        this.compHeight = height | 0;
    }

    // java.awt.Component.getToolkit()Ljava/awt/Toolkit;
    getToolkit(): Toolkit {
        return Toolkit.getDefaultToolkit();
    }

    // java.awt.Component.setCursor(Ljava/awt/Cursor;)V
    setCursor(cursor: Cursor | null): void {
        this.cursor = cursor;
        this.showCursor(cursor);
    }

    // java.awt.Component.getGraphics()Ljava/awt/Graphics;
    getGraphics(): Graphics | null {
        return this.$graphics;
    }

    // java.awt.Component.getFontMetrics(Ljava/awt/Font;)Ljava/awt/FontMetrics;
    getFontMetrics(font: Font | null): FontMetrics {
        return new FontMetrics(font, this.$ctx);
    }

    // java.awt.Component.createImage(Ljava/awt/image/ImageProducer;)Ljava/awt/Image;
    // java.awt.Component.createImage(II)Ljava/awt/Image;
    // One signature, not overloads: a client override of createImage(II) takes both shapes and
    // hands a producer back here.
    createImage(producerOrWidth: ImageProducer | number | null, height?: number): Image {
        if (typeof producerOrWidth === 'number') {
            const img = new Image();
            img.width = Math.max(1, producerOrWidth | 0);
            img.height = Math.max(1, (height ?? 1) | 0);
            return img;
        }
        if (producerOrWidth !== null) {
            const img = new ProducedImage(producerOrWidth);
            img.prepare(this);
            return img;
        }
        return new Image();
    }

    // java.awt.Component.prepareImage(Ljava/awt/Image;Ljava/awt/image/ImageObserver;)Z
    prepareImage(img: Image | null, observer: ImageObserver | null): boolean {
        if (img === null) {
            return true;
        }
        return img.prepare(observer);
    }

    // java.awt.Component.imageUpdate(Ljava/awt/Image;IIIII)Z
    imageUpdate(
        _img: Image | null,
        infoflags: number,
        _x: number,
        _y: number,
        _width: number,
        _height: number,
    ): boolean {
        return (infoflags & (32 | 128)) === 0;
    }

    // java.awt.Component.paint(Ljava/awt/Graphics;)V
    paint(_g: Graphics | null): void | Promise<void> {
    }
    // java.awt.Component.update(Ljava/awt/Graphics;)V
    update(g: Graphics | null): void | Promise<void> {
        return this.paint(g);
    }
    // java.awt.Component.repaint()V
    repaint(): void {
        void this.update(this.$graphics);
    }
    // java.awt.Component.setSize(II)V
    setSize(width: number, height: number): void {
        this.compWidth = width | 0;
        this.compHeight = height | 0;
        if (this.$canvas && (this.$canvas.width !== this.compWidth || this.$canvas.height !== this.compHeight)) {
            this.$canvas.width = this.compWidth;
            this.$canvas.height = this.compHeight;
            if (!isPageCanvas(this.$canvas)) {
                pageLink()?.post({ t: PageMessage.CanvasSize, width: this.compWidth, height: this.compHeight });
            }
            notifyCanvasResized(this.$canvas);
        }
    }
    // java.awt.Component.resize(II)V
    resize(width: number, height: number): void {
        this.setSize(width, height);
    }
    // java.awt.Component.getSize()Ljava/awt/Dimension;
    getSize(): Dimension {
        return { width: this.compWidth, height: this.compHeight };
    }

    // java.awt.Component.size()Ljava/awt/Dimension;
    size(): Dimension {
        return this.getSize();
    }

    // java.awt.Component.setLocation(II)V
    setLocation(x: number, y: number): void {
        this.$x = x;
        this.$y = y;
    }

    // java.awt.Component.getX()I
    getX(): number {
        return this.$x;
    }

    // java.awt.Component.getY()I
    getY(): number {
        return this.$y;
    }

    // java.awt.Component.getWidth()I
    getWidth(): number {
        return this.getSize().width;
    }

    // java.awt.Component.getHeight()I
    getHeight(): number {
        return this.getSize().height;
    }

    // The host routes the canvas's key events directly to its AWT listeners.
    // java.awt.Component.setFocusTraversalKeysEnabled(Z)V
    setFocusTraversalKeysEnabled(_enabled: boolean): void {
    }
    // java.awt.Component.setBounds(IIII)V
    setBounds(x: number, y: number, width: number, height: number): void {
        this.setLocation(x, y);
        this.setSize(width, height);
    }
    // java.awt.Component.setBackground(Ljava/awt/Color;)V
    setBackground(_c: Color | null): void {
    }
    // java.awt.Component.getTreeLock()Ljava/lang/Object;
    getTreeLock(): object {
        return Component.TREE_LOCK;
    }
    // java.awt.Component.getPeer()Ljava/awt/peer/ComponentPeer;
    getPeer(): ComponentPeer | null {
        // No native peer exists in the browser, but a displayable component has one, and clients ask
        // whether there is one yet (583-586's renderers refuse to start without).
        return this.isDisplayable() ? Component.PEER : null;
    }
    // java.awt.Component.setVisible(Z)V
    setVisible(visible: boolean): void {
        this.showing = visible;
        if (this.$canvas === null) {
            return;
        }
        if (isPageCanvas(this.$canvas)) {
            this.$canvas.hidden = !visible;
        } else {
            pageLink()?.post({ t: PageMessage.Visible, on: visible });
        }
    }
    // java.awt.Component.isShowing()Z
    isShowing(): boolean {
        return this.showing;
    }
    // java.awt.Component.isDisplayable()Z
    isDisplayable(): boolean {
        if (this.$canvas === null) {
            return this.showing;
        }
        return isPageCanvas(this.$canvas) ? this.$canvas.isConnected : this.showing;
    }
    // java.awt.Component.setIgnoreRepaint(Z)V
    setIgnoreRepaint(ignore: boolean): void {
        this.ignoreRepaint = ignore;
    }

    // java.awt.Component.addFocusListener(Ljava/awt/event/FocusListener;)V
    addFocusListener(l: FocusListener | null): void {
        if (l) {
            this.newEventsOnly = true;
            this.focusListeners.push(l);
        }
    }
    // java.awt.Component.removeFocusListener(Ljava/awt/event/FocusListener;)V
    removeFocusListener(l: FocusListener | null): void {
        const idx = l ? this.focusListeners.indexOf(l) : -1;
        if (idx !== -1) {
            this.focusListeners.splice(idx, 1);
        }
    }
    // java.awt.Component.addKeyListener(Ljava/awt/event/KeyListener;)V
    addKeyListener(l: KeyListener | null): void {
        if (l) {
            this.newEventsOnly = true;
            this.keyListeners.push(l);
        }
    }
    // java.awt.Component.removeKeyListener(Ljava/awt/event/KeyListener;)V
    removeKeyListener(l: KeyListener | null): void {
        const idx = l ? this.keyListeners.indexOf(l) : -1;
        if (idx !== -1) {
            this.keyListeners.splice(idx, 1);
        }
    }
    // java.awt.Component.addMouseListener(Ljava/awt/event/MouseListener;)V
    addMouseListener(l: MouseListener | null): void {
        if (l) {
            this.newEventsOnly = true;
            this.mouseListeners.push(l);
        }
    }
    // java.awt.Component.removeMouseListener(Ljava/awt/event/MouseListener;)V
    removeMouseListener(l: MouseListener | null): void {
        const idx = l ? this.mouseListeners.indexOf(l) : -1;
        if (idx !== -1) {
            this.mouseListeners.splice(idx, 1);
        }
    }
    // java.awt.Component.addMouseMotionListener(Ljava/awt/event/MouseMotionListener;)V
    addMouseMotionListener(l: MouseMotionListener | null): void {
        if (l) {
            this.newEventsOnly = true;
            this.mouseMotionListeners.push(l);
        }
    }
    // java.awt.Component.removeMouseMotionListener(Ljava/awt/event/MouseMotionListener;)V
    removeMouseMotionListener(l: MouseMotionListener | null): void {
        const idx = l ? this.mouseMotionListeners.indexOf(l) : -1;
        if (idx !== -1) {
            this.mouseMotionListeners.splice(idx, 1);
        }
    }
    // java.awt.Component.addMouseWheelListener(Ljava/awt/event/MouseWheelListener;)V
    addMouseWheelListener(l: MouseWheelListener | null): void {
        if (l) {
            this.newEventsOnly = true;
            this.mouseWheelListeners.push(l);
        }
    }
    // java.awt.Component.removeMouseWheelListener(Ljava/awt/event/MouseWheelListener;)V
    removeMouseWheelListener(l: MouseWheelListener | null): void {
        const idx = l ? this.mouseWheelListeners.indexOf(l) : -1;
        if (idx !== -1) {
            this.mouseWheelListeners.splice(idx, 1);
        }
    }
}

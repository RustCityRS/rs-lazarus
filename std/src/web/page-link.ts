// The connection between a client running in a dedicated worker and the page that hosts it
// (`page-host.ts`). The page has everything a worker lacks (the DOM, input, AudioContext,
// fullscreen, the cursor); the worker side of the runtime reaches it only through here.
// When a client runs on the page's own main thread there is no link (`pageLink()` is null) and
// the runtime uses the page directly.

import type { CursorImage } from '../java/awt/Cursor';
import type { AwtInput } from './page-input';

/** What the page knows that the worker cannot ask for itself, kept current by the page. */
export interface PageState {
    href: string;
    origin: string;
    search: string;
    protocol: string;
    host: string;
    pathname: string;
    viewportWidth: number;
    viewportHeight: number;
    screenWidth: number;
    screenHeight: number;
    devicePixelRatio: number;
    coarsePointer: boolean;
    fullscreenEnabled: boolean;
    fullscreen: boolean;
    hidden: boolean;
    /** `navigator.vendor` (a worker's navigator has none) */
    vendor: string;
    /** device-pixel size of the WebGPU surface laid over the client's canvas */
    glBackingWidth: number;
    glBackingHeight: number;
    /** device-pixel size of the upscaling surface over the client's canvas */
    scalerBackingWidth: number;
    scalerBackingHeight: number;
}

/** The page's first message to the worker: the canvases it draws on, transferred. */
export interface PageInit {
    t: 'init';
    state: PageState;
    /** the client's canvas (2D) */
    canvas: OffscreenCanvas;
    /** the WebGPU surface over it, shown while the client renders with GL */
    glSurface: OffscreenCanvas;
    /** the upscaling surface over it, shown when the page upscales the 2D canvas on the GPU */
    scalerSurface: OffscreenCanvas;
}

export type FromPage =
    | { t: 'state'; state: Partial<PageState> }
    | { t: 'input'; event: AwtInput }
    | { t: 'flush' }
    | { t: 'audio-port'; port: MessagePort };

/** A java.awt.Cursor as plain data. */
export interface CursorData {
    name: string | null;
    css: string | null;
    image: CursorImage | null;
}

export type ToPage =
    | { t: 'cursor'; cursor: CursorData | null }
    | { t: 'title'; title: string }
    | { t: 'fullscreen'; on: boolean }
    | { t: 'open'; url: string; target: string }
    | { t: 'canvas-size'; width: number; height: number }
    | { t: 'visible'; on: boolean }
    | { t: 'focus' }
    | { t: 'gl-surface'; visible: boolean }
    | { t: 'scaler'; gpu: boolean }
    | { t: 'clipboard-write'; text: string }
    | { t: 'signlink-audio'; cmd: SignlinkAudioCommand };

export type SignlinkAudioCommand =
    | { kind: 'init'; soundfonts: readonly string[] }
    | { kind: 'midi'; bytes: Uint8Array; vol: number; fade: boolean }
    | { kind: 'midi-volume'; vol: number }
    | { kind: 'midi-stop'; fade: boolean }
    | { kind: 'wave'; bytes: Uint8Array; vol: number }
    | { kind: 'wave-volume'; vol: number };

export interface PageLink {
    readonly state: PageState;
    post(message: ToPage, transfer?: Transferable[]): void;
    /** Adds a handler for messages of one type; returns a function that removes it. */
    on<T extends FromPage['t']>(type: T, handler: (message: Extract<FromPage, { t: T }>) => void): () => void;
}

let current: PageLink | null = null;
const handlers = new Map<string, Set<(m: FromPage) => void>>();

/** The page's link when this client runs in a worker, else null. */
export function pageLink(): PageLink | null {
    return current;
}

/** Connects this worker to its page (see `bootApplet`). */
export function connectPage(port: { postMessage(m: unknown, t?: Transferable[]): void }, initial: PageState): PageLink {
    const state: PageState = { ...initial };
    const link: PageLink = {
        state,
        post(message, transfer) {
            port.postMessage(message, transfer ?? []);
        },
        on(type, handler) {
            let set = handlers.get(type);
            if (set === undefined) {
                set = new Set();
                handlers.set(type, set);
            }
            const h = handler as (m: FromPage) => void;
            set.add(h);
            return () => set!.delete(h);
        },
    };
    current = link;
    link.on('state', (m) => Object.assign(state, m.state));
    link.on('input', (m) => {
        for (const target of inputTargets) target.$input(m.event);
    });
    return link;
}

/** Hands a message from the page to the handlers registered for its type. */
export function deliverFromPage(message: FromPage): void {
    const set = handlers.get(message.t);
    if (set !== undefined) for (const h of set) h(message);
}

interface InputTarget {
    $input(event: AwtInput): void;
}

/** The components on the page's canvas, which get its input (as each would from its own listeners). */
const inputTargets = new Set<InputTarget>();

/** Adds `target` to the components that get the page's input, or with null removes `only`. */
export function setInputTarget(target: InputTarget | null, only?: InputTarget): void {
    if (target !== null) inputTargets.add(target);
    else if (only !== undefined) inputTargets.delete(only);
}

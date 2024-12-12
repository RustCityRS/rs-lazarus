// Copied by rs-lazarus from its std/src/web/page-link.ts into the Old School RuneScape (rev 228)
// client (built 2024-12-12), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The connection between a client running in a dedicated worker and the page that hosts it
// (`page-host.ts`). The page has everything a worker lacks (the DOM, input, AudioContext,
// fullscreen, the cursor); the worker side of the runtime reaches it only through here.
// When a client runs on the page's own main thread there is no link (`pageLink()` is null) and
// the runtime uses the page directly.

import type { CursorImage } from '../java/awt/Cursor';
import type { AwtInput } from './page-input';

export const enum PageMessage {
    Init,
    State,
    Input,
    Flush,
    AudioPort,
    Cursor,
    Title,
    Fullscreen,
    Open,
    CanvasSize,
    Visible,
    Focus,
    GlSurface,
    Scaler,
    ClipboardWrite,
    SignlinkAudio,
    Splash,
    Ready,
    BootError,
}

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
    t: PageMessage.Init;
    state: PageState;
    /** the client's canvas (2D) */
    canvas: OffscreenCanvas;
    /** the WebGPU surface over it, shown while the client renders with GL */
    glSurface: OffscreenCanvas;
    /** the upscaling surface over it, shown when the page upscales the 2D canvas on the GPU */
    scalerSurface: OffscreenCanvas;
}

export type FromPage =
    | { t: PageMessage.State; state: Partial<PageState> }
    | { t: PageMessage.Input; event: AwtInput }
    | { t: PageMessage.Flush }
    | { t: PageMessage.AudioPort; port: MessagePort };

/** A java.awt.Cursor as plain data. */
export interface CursorData {
    name: string | null;
    css: string | null;
    image: CursorImage | null;
}

export type ToPage =
    | { t: PageMessage.Ready }
    | { t: PageMessage.BootError; message: string }
    | { t: PageMessage.Cursor; cursor: CursorData | null }
    | { t: PageMessage.Title; title: string }
    | { t: PageMessage.Fullscreen; on: boolean }
    | { t: PageMessage.Open; url: string; target: string }
    | { t: PageMessage.CanvasSize; width: number; height: number }
    | { t: PageMessage.Visible; on: boolean }
    | { t: PageMessage.Focus }
    | { t: PageMessage.GlSurface; visible: boolean }
    | { t: PageMessage.Scaler; gpu: boolean }
    | { t: PageMessage.ClipboardWrite; text: string }
    | { t: PageMessage.SignlinkAudio; cmd: SignlinkAudioCommand }
    | { t: PageMessage.Splash; url: string | null; center?: boolean; bgColor?: string };

/** Show a startup error on the page, including one reported before the game worker is ready. */
export function showClientBootError(message: string): void {
    if (typeof document === 'undefined') {
        globalThis.postMessage({ t: PageMessage.BootError, message } satisfies ToPage);
        return;
    }
    const note = document.createElement('p');
    note.textContent = message;
    note.style.cssText = 'position:fixed;inset:0;margin:0;display:flex;align-items:center;justify-content:center;padding:1em;background:#000;color:#fff;font:16px sans-serif;text-align:center;z-index:100;';
    document.body.appendChild(note);
}

export const enum AudioCommand {
    Init,
    Midi,
    MidiVolume,
    MidiStop,
    Wave,
    WaveVolume,
}

export type SignlinkAudioCommand =
    | { kind: AudioCommand.Init; soundfonts: readonly string[] }
    | { kind: AudioCommand.Midi; bytes: Uint8Array; vol: number; fade: boolean }
    | { kind: AudioCommand.MidiVolume; vol: number }
    | { kind: AudioCommand.MidiStop; fade: boolean }
    | { kind: AudioCommand.Wave; bytes: Uint8Array; vol: number }
    | { kind: AudioCommand.WaveVolume; vol: number };

export interface PageLink {
    readonly state: PageState;
    post(message: ToPage, transfer?: Transferable[]): void;
    /** Adds a handler for messages of one type; returns a function that removes it. */
    on<T extends FromPage['t']>(type: T, handler: (message: Extract<FromPage, { t: T }>) => void): () => void;
}

let current: PageLink | null = null;
const handlers = new Map<FromPage['t'], Set<(m: FromPage) => void>>();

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
    link.on(PageMessage.State, (m) => Object.assign(state, m.state));
    link.on(PageMessage.Input, (m) => {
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

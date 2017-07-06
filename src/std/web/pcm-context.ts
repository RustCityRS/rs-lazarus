// Copied by rs-lazarus from its std/src/web/pcm-context.ts into the Old School RuneScape (rev 149)
// client (built 2017-07-06), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The page's AudioContext with the PCM worklet (`pcm-worklet.ts`) that a client's `SourceDataLine`s
// play through (`pcm-out.ts`): the worklet plays on the audio thread from its own buffer, so a long
// frame of the client's does not starve it. Used by the page of a client on its main thread (whose
// lines talk to the worklet from the same thread) and by the page of a client in a worker
// (`page-audio.ts`, which hands the worker the worklet's port).

import { pcmWorkletSource } from './pcm-worklet';

type AudioWindow = Window & {
    AudioContext?: typeof AudioContext;
    webkitAudioContext?: typeof AudioContext;
    AudioWorkletNode?: typeof AudioWorkletNode;
};

/** Whether this page can run the PCM worklet (AudioWorklet needs a secure context: https or localhost). */
export function pcmWorkletSupported(): boolean {
    return typeof window !== 'undefined' && typeof AudioWorkletNode !== 'undefined';
}

/** Chromium's AudioWorklet thread takes its inspector URL from the AudioContext's owning document. */
function preparePcmOwner(fallback: typeof AudioContext, ready: (ctor: typeof AudioContext, name: string) => void): void {
    const frame = document.createElement('iframe');
    const url = URL.createObjectURL(new Blob(['<!doctype html>'], { type: 'text/html' }));
    const name = url.slice(url.lastIndexOf('/') + 1);
    frame.hidden = true;
    frame.allow = 'autoplay';
    const finish = (ctor?: typeof AudioContext) => {
        frame.onload = frame.onerror = null;
        URL.revokeObjectURL(url);
        if (!ctor) frame.remove();
        ready(ctor ?? fallback, name);
    };
    frame.onload = () => {
        let ctor: typeof AudioContext | undefined;
        try {
            const child = frame.contentWindow as AudioWindow | null;
            if (child?.location.href === url && child.AudioWorkletNode) ctor = child.AudioContext ?? child.webkitAudioContext;
        } catch {
            // A host's frame-src policy can replace the blob document with an inaccessible error page.
        }
        finish(ctor);
    };
    frame.onerror = () => finish();
    try {
        frame.src = url;
        (document.body ?? document.documentElement).appendChild(frame);
    } catch {
        finish();
    }
}

export class PcmContext {
    private ctx: AudioContext | null = null;
    private started = false;

    /**
     * `sendPort` gets the lines' end of the channel to the worklet, once there is one; `onRunning`
     * hears of the context whenever it has been made to run (for other sound on the same context).
     */
    constructor(
        private readonly sendPort: (port: MessagePort) => void,
        private readonly onRunning: (ctx: AudioContext) => void = () => { },
    ) {
    }

    get context(): AudioContext | null {
        return this.ctx;
    }

    start(): void {
        const page = window as AudioWindow;
        const pageCtor = page.AudioContext ?? page.webkitAudioContext;
        if (!pageCtor || this.started) {
            return;
        }
        this.started = true;
        let audioCtor: typeof AudioContext | undefined = pageCtor;
        let processorName: string | undefined;
        let requested = false;
        // An AudioContext runs only once the browser lets the page make sound: after a click or key on it,
        // or from the start when, say, a click on the same site opened it (the website, where a world is
        // picked). One made before then starts suspended and logs a warning, so it is made once sound is
        // allowed. The lines get the worklet's port then, and open the ones they already have (pcm-out).
        const open = () => {
            if (!audioCtor) {
                requested = true;
                return;
            }
            let ctx = this.ctx;
            if (ctx === null) {
                ctx = new audioCtor();
                this.ctx = ctx;
                if (processorName) {
                    void this.connectWorklet(ctx, processorName);
                }
            }
            const c = ctx;
            if (c.state === 'suspended') {
                void c.resume().then(() => this.onRunning(c)).catch(() => { });
            } else {
                this.onRunning(c);
            }
        };
        const activation = (navigator as { userActivation?: { hasBeenActive: boolean } }).userActivation;
        const gesture = () => {
            // a touch-down, for one, is not yet a gesture that lets audio start
            if (activation === undefined || activation.hasBeenActive) {
                open();
            }
        };
        window.addEventListener('pointerdown', gesture, { passive: true });
        window.addEventListener('pointerup', gesture, { passive: true });
        window.addEventListener('keydown', gesture, { passive: true });
        window.addEventListener('touchend', gesture, { passive: true });
        document.addEventListener('visibilitychange', () => {
            if (!document.hidden && this.ctx !== null) {
                open();
            }
        });
        if (pcmWorkletSupported()) {
            audioCtor = undefined;
            preparePcmOwner(pageCtor, (ctor, name) => {
                audioCtor = ctor;
                processorName = name;
                if (requested) {
                    open();
                }
            });
        }
        void soundAllowed().then((allowed) => {
            if (allowed) {
                open();
            }
        });
    }

    /** AudioWorkletNode uses the same registration name as the SourceDataLine processor in the module. */
    private async connectWorklet(ctx: AudioContext, name: string): Promise<void> {
        if (ctx.audioWorklet === undefined) {
            return;
        }
        const url = URL.createObjectURL(new Blob([pcmWorkletSource(name)], { type: 'text/javascript' }));
        try {
            await ctx.audioWorklet.addModule(url);
        } finally {
            URL.revokeObjectURL(url);
        }
        const node = new AudioWorkletNode(ctx, name, {
            numberOfInputs: 0,
            numberOfOutputs: 1,
            outputChannelCount: [2],
        });
        node.connect(ctx.destination);
        const channel = new MessageChannel();
        node.port.postMessage({ port: channel.port1 }, [channel.port1]);
        this.sendPort(channel.port2);
    }
}

/** A silent 10 ms WAV. */
const SILENCE =
    'data:audio/wav;base64,UklGRnQAAABXQVZFZm10IBAAAAABAAEAQB8AAEAfAAABAAgAZGF0YVAAAACAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgA==';

/**
 * Whether the browser lets the page make sound now, without a gesture. Firefox says; elsewhere an unmuted
 * media element is let play by the same rule as an AudioContext, and is refused with a rejected promise
 * rather than a console warning.
 */
function soundAllowed(): Promise<boolean> {
    const nav = navigator as { getAutoplayPolicy?: (type: 'audiocontext') => string };
    if (typeof nav.getAutoplayPolicy === 'function') return Promise.resolve(nav.getAutoplayPolicy('audiocontext') === 'allowed');
    if (typeof Audio === 'undefined') return Promise.resolve(false);
    const probe = new Audio(SILENCE);
    return probe.play().then(
        () => {
            probe.pause();
            return true;
        },
        () => false,
    );
}

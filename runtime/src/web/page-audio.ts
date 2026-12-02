// The page's audio for a client running in a worker: one AudioContext (which browsers only let
// play after a user gesture) with the PCM worklet the worker writes `SourceDataLine` samples to,
// and a player for old clients' signlink music and effects.

import { SignlinkAudioPlayer } from './audio';
import type { SignlinkAudioCommand } from './page-link';
import { PCM_WORKLET_NAME, PCM_WORKLET_SOURCE } from './pcm-worklet';

export class PageAudio {
    private ctx: AudioContext | null = null;
    private signlink: SignlinkAudioPlayer | null = null;

    /** `sendPort` passes the worker its end of the channel to the worklet. */
    constructor(private readonly sendPort: (port: MessagePort) => void) {}

    start(): void {
        const AudioCtx =
            window.AudioContext ??
            (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
        if (!AudioCtx) return;
        // An AudioContext runs only once the browser lets the page make sound: after a click or key on it,
        // or from the start when, say, a click on the same site opened it (the website, where a world is
        // picked). One made before then starts suspended and logs a warning, so it is made once sound is
        // allowed. The worker gets the worklet's port then, and opens the lines it already has (pcm-out).
        const open = () => {
            let ctx = this.ctx;
            if (ctx === null) {
                ctx = new AudioCtx();
                this.ctx = ctx;
                void this.connectWorklet(ctx);
            }
            const c = ctx;
            if (c.state === 'suspended') {
                void c.resume().then(() => this.signlink?.setContext(c)).catch(() => {});
            } else {
                this.signlink?.setContext(c);
            }
        };
        const activation = (navigator as { userActivation?: { hasBeenActive: boolean } }).userActivation;
        const gesture = () => {
            // a touch-down, for one, is not yet a gesture that lets audio start
            if (activation === undefined || activation.hasBeenActive) open();
        };
        window.addEventListener('pointerdown', gesture, { passive: true });
        window.addEventListener('pointerup', gesture, { passive: true });
        window.addEventListener('keydown', gesture, { passive: true });
        window.addEventListener('touchend', gesture, { passive: true });
        document.addEventListener('visibilitychange', () => {
            if (!document.hidden && this.ctx !== null) open();
        });
        void soundAllowed().then((allowed) => {
            if (allowed) open();
        });
    }

    private async connectWorklet(ctx: AudioContext): Promise<void> {
        if (ctx.audioWorklet === undefined) return;
        const url = URL.createObjectURL(new Blob([PCM_WORKLET_SOURCE], { type: 'text/javascript' }));
        try {
            await ctx.audioWorklet.addModule(url);
        } finally {
            URL.revokeObjectURL(url);
        }
        const node = new AudioWorkletNode(ctx, PCM_WORKLET_NAME, {
            numberOfInputs: 0,
            numberOfOutputs: 1,
            outputChannelCount: [2],
        });
        node.connect(ctx.destination);
        const channel = new MessageChannel();
        node.port.postMessage({ port: channel.port1 }, [channel.port1]);
        this.sendPort(channel.port2);
    }

    signlinkCommand(cmd: SignlinkAudioCommand): void {
        if (this.signlink === null) {
            this.signlink = new SignlinkAudioPlayer();
            if (this.ctx !== null) this.signlink.setContext(this.ctx);
        }
        this.signlink.handle(cmd);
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

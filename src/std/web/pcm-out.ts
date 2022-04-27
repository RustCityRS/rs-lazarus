// Copied by rs-lazarus from its std/src/web/pcm-out.ts into the Old School RuneScape (rev 205)
// client (built 2022-04-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The client's end of the PCM worklet (`pcm-worklet.ts`): the client's `SourceDataLine`s send their
// samples here, and the worklet's reports of how far each line has played come back here. The page
// connects the port once it has created the AudioContext (`pcm-context.ts`): on the same thread for
// a client on the page's main thread, or handed to a client's worker.

import { type FromPcmWorklet, PcmMessage, type ToPcmWorklet } from './pcm-worklet';

/** Whether the host plays `SourceDataLine`s through the worklet (`enablePcmOut`). */
let enabled = false;
/** What sets the worklet up, run when the first line opens (a client that plays none needs none). */
let starter: (() => void) | null = null;
let port: MessagePort | null = null;
let nextId = 1;
const lines = new Set<PcmOut>();
const reports = new Map<number, { played: number; at: number }>();

/** A line counts as playing while the worklet reports on it; a suspended context does not. */
const RUNNING_WITHIN_MS = 250;

function now(): number {
    return typeof performance !== 'undefined' ? performance.now() : Date.now();
}

function send(message: ToPcmWorklet, transfer: Transferable[] = []): void {
    port?.postMessage(message, transfer);
}

/**
 * Plays the client's `SourceDataLine`s through the worklet: called by a host that sets the worklet
 * up, which `start` does (once, when the first line opens; a worker's page does it unasked). Until
 * the port is connected (sound is allowed), the lines pace their writes by the clock.
 */
export function enablePcmOut(start?: () => void): void {
    enabled = true;
    starter = start ?? null;
}

/** Whether `SourceDataLine`s play through the worklet (rather than scheduling their own buffers). */
export function pcmOutEnabled(): boolean {
    return enabled;
}

/** Connects the worklet's port (from the page) and opens the lines that already exist. */
export function attachPcmPort(p: MessagePort): void {
    port = p;
    p.onmessage = (e: MessageEvent<FromPcmWorklet>) => {
        const at = now();
        for (const l of e.data.lines) reports.set(l.id, { played: l.played, at });
    };
    for (const line of lines) send({ t: PcmMessage.Open, id: line.id, rate: line.rate });
}

export class PcmOut {
    readonly id = nextId++;
    /** frames sent to the worklet */
    private sent = 0;

    constructor(readonly rate: number) {
        if (starter !== null) {
            const start = starter;
            starter = null;
            start();
        }
        lines.add(this);
        send({ t: PcmMessage.Open, id: this.id, rate });
    }

    /** Whether the audio is actually playing (the page's context runs and the worklet reports). */
    playing(): boolean {
        const r = reports.get(this.id);
        return port !== null && r !== undefined && now() - r.at < RUNNING_WITHIN_MS;
    }

    /** Frames sent but not yet played, or null while not playing. */
    queuedFrames(): number | null {
        const r = reports.get(this.id);
        if (!this.playing() || r === undefined) {
            return null;
        }
        const played = Math.min(this.sent, r.played + ((now() - r.at) / 1000) * this.rate);
        return Math.max(0, this.sent - played);
    }

    /** Sends interleaved stereo frames (taking ownership of the array). */
    write(frames: Float32Array): void {
        this.sent += frames.length >> 1;
        send({ t: PcmMessage.Pcm, id: this.id, frames }, [frames.buffer]);
    }

    flush(): void {
        send({ t: PcmMessage.Flush, id: this.id });
        const r = reports.get(this.id);
        if (r !== undefined) {
            r.played = this.sent;
        }
    }

    close(): void {
        lines.delete(this);
        reports.delete(this.id);
        send({ t: PcmMessage.Close, id: this.id });
    }
}

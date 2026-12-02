// The worker's end of the PCM worklet (`pcm-worklet.ts`): `SourceDataLine`s of a worker-hosted
// client send their samples here, and the worklet's reports of how far each line has played come
// back here. The page hands over the port once it has created the AudioContext.

import type { FromPcmWorklet, ToPcmWorklet } from './pcm-worklet';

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

/** Connects the worklet's port (sent by the page) and opens the lines that already exist. */
export function attachPcmPort(p: MessagePort): void {
    port = p;
    p.onmessage = (e: MessageEvent<FromPcmWorklet>) => {
        const at = now();
        for (const l of e.data.lines) reports.set(l.id, { played: l.played, at });
    };
    for (const line of lines) send({ t: 'open', id: line.id, rate: line.rate });
}

export class PcmOut {
    readonly id = nextId++;
    /** frames sent to the worklet */
    private sent = 0;

    constructor(readonly rate: number) {
        lines.add(this);
        send({ t: 'open', id: this.id, rate });
    }

    /** Whether the audio is actually playing (the page's context runs and the worklet reports). */
    playing(): boolean {
        const r = reports.get(this.id);
        return port !== null && r !== undefined && now() - r.at < RUNNING_WITHIN_MS;
    }

    /** Frames sent but not yet played, or null while not playing. */
    queuedFrames(): number | null {
        const r = reports.get(this.id);
        if (!this.playing() || r === undefined) return null;
        const played = Math.min(this.sent, r.played + ((now() - r.at) / 1000) * this.rate);
        return Math.max(0, this.sent - played);
    }

    /** Sends interleaved stereo frames (taking ownership of the array). */
    write(frames: Float32Array): void {
        this.sent += frames.length >> 1;
        send({ t: 'pcm', id: this.id, frames }, [frames.buffer]);
    }

    flush(): void {
        send({ t: 'flush', id: this.id });
        const r = reports.get(this.id);
        if (r !== undefined) r.played = this.sent;
    }

    close(): void {
        lines.delete(this);
        reports.delete(this.id);
        send({ t: 'close', id: this.id });
    }
}

// The AudioWorklet that plays the PCM a worker-hosted client writes to its `SourceDataLine`s.
// The client's worker talks to it directly over a MessagePort (the page only sets that up), so
// samples never pass through the page's main thread. Each line is a ring of stereo frames at the
// line's own sample rate; the processor mixes the lines into the output, resampling linearly, and
// regularly tells the worker how far each line has played, which paces the client's writes.

/** Messages from the worker to the worklet. */
export type ToPcmWorklet =
    | { t: 'open'; id: number; rate: number }
    | { t: 'pcm'; id: number; frames: Float32Array }
    | { t: 'flush'; id: number }
    | { t: 'close'; id: number };

/** From the worklet: frames of line `id` played so far (`played`), at audio time `time` seconds. */
export interface FromPcmWorklet {
    t: 'played';
    lines: { id: number; played: number }[];
    time: number;
}

export const PCM_WORKLET_NAME = 'lazarus-pcm';

/** The processor's source, loaded with `audioWorklet.addModule` from a blob URL. */
export const PCM_WORKLET_SOURCE = `
const RING_FRAMES = 1 << 17;
class LazarusPcm extends AudioWorkletProcessor {
    constructor() {
        super();
        this.lines = new Map();
        this.link = null;
        this.sinceReport = 0;
        this.port.onmessage = (e) => {
            if (e.data && e.data.port) {
                this.link = e.data.port;
                this.link.onmessage = (m) => this.onLine(m.data);
            }
        };
    }
    onLine(m) {
        if (m.t === 'open') {
            this.lines.set(m.id, { rate: m.rate, ring: new Float32Array(RING_FRAMES * 2), written: 0, pos: 0 });
        } else if (m.t === 'pcm') {
            const line = this.lines.get(m.id);
            if (!line) return;
            const f = m.frames;
            const n = f.length >> 1;
            // never overrun what has not been played: drop the oldest instead
            if (line.written + n - Math.floor(line.pos) > RING_FRAMES) line.pos = line.written + n - RING_FRAMES;
            for (let i = 0; i < n; i++) {
                const at = ((line.written + i) & (RING_FRAMES - 1)) << 1;
                line.ring[at] = f[i << 1];
                line.ring[at + 1] = f[(i << 1) + 1];
            }
            line.written += n;
        } else if (m.t === 'flush') {
            const line = this.lines.get(m.id);
            if (line) line.pos = line.written;
        } else if (m.t === 'close') {
            this.lines.delete(m.id);
        }
    }
    process(_inputs, outputs) {
        const out = outputs[0];
        const left = out[0];
        const right = out.length > 1 ? out[1] : null;
        left.fill(0);
        if (right) right.fill(0);
        for (const line of this.lines.values()) {
            const step = line.rate / sampleRate;
            const ring = line.ring;
            let pos = line.pos;
            for (let i = 0; i < left.length; i++) {
                const i0 = Math.floor(pos);
                if (i0 + 1 >= line.written) break;
                const frac = pos - i0;
                const a = (i0 & (RING_FRAMES - 1)) << 1;
                const b = ((i0 + 1) & (RING_FRAMES - 1)) << 1;
                const l = ring[a] + (ring[b] - ring[a]) * frac;
                const r = ring[a + 1] + (ring[b + 1] - ring[a + 1]) * frac;
                if (right) {
                    left[i] += l;
                    right[i] += r;
                } else {
                    left[i] += (l + r) * 0.5;
                }
                pos += step;
            }
            line.pos = pos;
        }
        this.sinceReport += left.length;
        if (this.link && this.sinceReport >= 1024) {
            this.sinceReport = 0;
            const lines = [];
            for (const [id, line] of this.lines) lines.push({ id, played: Math.floor(line.pos) });
            this.link.postMessage({ t: 'played', lines, time: currentTime });
        }
        return true;
    }
}
registerProcessor('${PCM_WORKLET_NAME}', LazarusPcm);
`;

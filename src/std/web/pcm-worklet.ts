// Copied by rs-lazarus from its std/src/web/pcm-worklet.ts into the Old School RuneScape (rev 183)
// client (built 2019-08-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The AudioWorklet that plays the PCM a client writes to its `SourceDataLine`s. The client talks to
// it directly over a MessagePort (`pcm-out.ts`; the page sets that up, `pcm-context.ts`): from the
// page's main thread, or from the client's worker without passing through the page. Each line is a
// ring of stereo frames at the line's own sample rate; the processor mixes the lines into the
// output, resampling linearly, and regularly tells the client how far each line has played, which
// paces the client's writes.

export const enum PcmMessage {
    Open,
    Pcm,
    Flush,
    Close,
    Played,
}

/** Messages from the client to the worklet. */
export type ToPcmWorklet =
    | { t: PcmMessage.Open; id: number; rate: number }
    | { t: PcmMessage.Pcm; id: number; frames: Float32Array }
    | { t: PcmMessage.Flush; id: number }
    | { t: PcmMessage.Close; id: number };

/** From the worklet: frames of line `id` played so far (`played`), at audio time `time` seconds. */
export interface FromPcmWorklet {
    t: PcmMessage.Played;
    lines: { id: number; played: number }[];
    time: number;
}

/** AudioWorklet.addModule registers the SourceDataLine mixer under its owner's blob UUID. */
export function pcmWorkletSource(name: string): string {
    return `
const RING_FRAMES = 1 << 17;
// A line never starts or stops mid-waveform, which clicks: it fades in when it starts (and after
// running dry), and out when it is flushed, closed or runs dry, over this long.
const FADE_SECONDS = 0.005;
class LazarusPcm extends AudioWorkletProcessor {
    constructor() {
        super();
        this.lines = new Map();
        /** closed lines, fading out what they still had */
        this.closing = [];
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
        if (m.t === ${PcmMessage.Open}) {
            if (!this.lines.has(m.id)) {
                this.lines.set(m.id, {
                    rate: m.rate, ring: new Float32Array(RING_FRAMES * 2), written: 0, pos: 0,
                    gain: 0, skipTo: -1, lastL: 0, lastR: 0,
                });
            }
        } else if (m.t === ${PcmMessage.Pcm}) {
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
        } else if (m.t === ${PcmMessage.Flush}) {
            // what is queued fades out, then is skipped; what comes after plays from there
            const line = this.lines.get(m.id);
            if (line) line.skipTo = line.written;
        } else if (m.t === ${PcmMessage.Close}) {
            const line = this.lines.get(m.id);
            if (line) {
                this.lines.delete(m.id);
                this.closing.push(line);
            }
        }
    }
    mix(line, left, right, fadeStep, closing) {
        const step = line.rate / sampleRate;
        const ring = line.ring;
        let pos = line.pos;
        let gain = line.gain;
        let l = line.lastL;
        let r = line.lastR;
        for (let i = 0; i < left.length; i++) {
            const i0 = Math.floor(pos);
            if (i0 + 1 < line.written) {
                const frac = pos - i0;
                const a = (i0 & (RING_FRAMES - 1)) << 1;
                const b = ((i0 + 1) & (RING_FRAMES - 1)) << 1;
                l = ring[a] + (ring[b] - ring[a]) * frac;
                r = ring[a + 1] + (ring[b + 1] - ring[a + 1]) * frac;
                pos += step;
                gain = closing || line.skipTo >= 0 ? Math.max(0, gain - fadeStep) : Math.min(1, gain + fadeStep);
            } else {
                // out of samples: the last one fades rather than dropping to silence
                gain = Math.max(0, gain - fadeStep);
            }
            if (gain > 0) {
                if (right) {
                    left[i] += l * gain;
                    right[i] += r * gain;
                } else {
                    left[i] += (l + r) * 0.5 * gain;
                }
            }
            if (gain <= 0) {
                if (closing) break;
                if (line.skipTo >= 0) {
                    pos = Math.max(pos, line.skipTo);
                    line.skipTo = -1;
                }
            }
        }
        line.pos = pos;
        line.gain = gain;
        line.lastL = l;
        line.lastR = r;
    }
    process(_inputs, outputs) {
        const out = outputs[0];
        const left = out[0];
        const right = out.length > 1 ? out[1] : null;
        left.fill(0);
        if (right) right.fill(0);
        const fadeStep = 1 / (FADE_SECONDS * sampleRate);
        for (const line of this.lines.values()) this.mix(line, left, right, fadeStep, false);
        for (let k = this.closing.length - 1; k >= 0; k--) {
            const line = this.closing[k];
            this.mix(line, left, right, fadeStep, true);
            if (line.gain <= 0) this.closing.splice(k, 1);
        }
        this.sinceReport += left.length;
        if (this.link && this.sinceReport >= 1024) {
            this.sinceReport = 0;
            const lines = [];
            // flushed frames count as played, as the client's flush took them
            for (const [id, line] of this.lines) lines.push({ id, played: Math.max(Math.floor(line.pos), line.skipTo) });
            this.link.postMessage({ t: ${PcmMessage.Played}, lines, time: currentTime });
        }
        return true;
    }
}
registerProcessor(${JSON.stringify(name)}, LazarusPcm);
`;
}

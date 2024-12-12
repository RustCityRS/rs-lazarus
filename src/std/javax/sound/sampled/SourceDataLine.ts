// Copied by rs-lazarus from its std/src/javax/sound/sampled/SourceDataLine.ts into the Old School
// RuneScape (rev 228) client (built 2024-12-12), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { AudioFormat } from './AudioFormat';
import { DataLine } from './DataLine';
import { PcmOut, pcmOutEnabled } from '../../../web/pcm-out';

function wallClockSec(): number {
    return (typeof performance !== 'undefined' ? performance.now() : Date.now()) / 1000;
}

// javax.sound.sampled.SourceDataLine
// Samples go to the page's PCM worklet (`web/pcm-out.ts`), which plays them on the audio thread
// from its own buffer and reports how far it has played; until it plays (no user gesture yet), a
// wall clock paces writes. Where the host has no worklet (a page that is not a secure context):
// Web Audio API scheduled PCM buffers with an exact 1.0x monotonic playhead clock.
export class SourceDataLine extends DataLine {
    private static readonly COALESCE_FRAMES = 1024;

    private ctx: AudioContext | null = null;
    private usingCtxClock = false;
    private playEndSec = 0;
    private scheduledEndSec = 0;
    private opened = false;
    private running = false;
    private unlockBound = false;

    private pendingL: Float32Array = new Float32Array(SourceDataLine.COALESCE_FRAMES * 2);
    private pendingR: Float32Array = new Float32Array(SourceDataLine.COALESCE_FRAMES * 2);
    private pendingFrames = 0;

    private format: AudioFormat | null;
    private bufferBytes: number;
    /** the worklet line, when the host plays lines through the worklet */
    private out: PcmOut | null = null;

    // Browser implementation of the javax.sound.sampled.SourceDataLine opened by javax.sound.sampled.AudioSystem.
    constructor(format: AudioFormat | null, bufferBytes: number) {
        super();
        this.format = format;
        this.bufferBytes = bufferBytes;
    }

    // Reads the negotiated sample rate of javax.sound.sampled.SourceDataLine.
    private getSampleRate(): number {
        return this.format?.sampleRate || 22050;
    }

    // Reads the negotiated channel count of javax.sound.sampled.SourceDataLine.
    private getChannels(): number {
        return Math.max(1, Math.min(2, this.format?.channels || 1));
    }

    // Computes the PCM frame width for javax.sound.sampled.SourceDataLine.
    private getBytesPerFrame(): number {
        return this.getChannels() * Math.max(1, (this.format?.sampleSizeInBits || 16) >> 3);
    }

    // Computes the buffer capacity for javax.sound.sampled.SourceDataLine.
    private getCapacityBytes(): number {
        const bpf = this.getBytesPerFrame();
        return Math.max(bpf * 1024, this.bufferBytes | 0);
    }

    // Updates the played frame count of javax.sound.sampled.SourceDataLine from the host clock.
    private syncClock(): number {
        if (this.out !== null) {
            return wallClockSec();
        }
        const ctxRunning = this.ctx !== null && this.ctx.state === 'running';
        if (ctxRunning !== this.usingCtxClock) {
            const oldNow = this.usingCtxClock && this.ctx ? this.ctx.currentTime : wallClockSec();
            const remaining = Math.max(0, this.playEndSec - oldNow);
            const newNow = ctxRunning ? this.ctx!.currentTime : wallClockSec();
            this.usingCtxClock = ctxRunning;
            this.playEndSec = newNow + remaining;
            this.scheduledEndSec = newNow + Math.min(remaining, 0.04);
            this.pendingFrames = 0;
            return newNow;
        }
        return ctxRunning ? this.ctx!.currentTime : wallClockSec();
    }

    // Acquires the AudioContext backing javax.sound.sampled.SourceDataLine.
    private ensureContext(): AudioContext | null {
        if (this.ctx !== null) {
            return this.ctx;
        }
        if (pcmOutEnabled()) {
            return null;
        }
        const AudioCtx =
            typeof window !== 'undefined'
                ? window.AudioContext ??
                (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
                : undefined;
        if (!AudioCtx) {
            return null;
        }
        const sr = this.getSampleRate();
        try {
            this.ctx = new AudioCtx({ sampleRate: sr });
        } catch {
            try {
                this.ctx = new AudioCtx();
            } catch {
                this.ctx = null;
            }
        }
        if (this.ctx !== null) {
            this.bindUserGestureUnlock();
        }
        return this.ctx;
    }

    // Resumes the javax.sound.sampled.SourceDataLine audio context after browser user activation.
    private bindUserGestureUnlock(): void {
        if (this.unlockBound || typeof window === 'undefined') {
            return;
        }
        this.unlockBound = true;
        const unlock = (): void => {
            if (this.ctx && this.ctx.state === 'suspended') {
                void this.ctx.resume().catch(() => { });
            }
        };
        window.addEventListener('pointerdown', unlock, { passive: true });
        window.addEventListener('keydown', unlock, { passive: true });
    }

    // javax.sound.sampled.SourceDataLine.open(Ljavax/sound/sampled/AudioFormat;I)V
    override open(format?: AudioFormat | null, bufferSize?: number): void {
        if (format !== undefined && format !== null) {
            this.format = format;
        }
        if (bufferSize !== undefined) {
            this.bufferBytes = bufferSize | 0;
        }
        this.opened = true;
        this.pendingFrames = 0;
        if (pcmOutEnabled()) {
            this.out?.close();
            this.out = new PcmOut(this.getSampleRate());
        }
        this.ensureContext();
        const now = this.syncClock();
        this.playEndSec = now;
        this.scheduledEndSec = now;
    }

    // javax.sound.sampled.DataLine.start()V
    override start(): void {
        this.running = true;
        const ctx = this.ensureContext();
        if (ctx && ctx.state === 'suspended') {
            void ctx.resume().catch(() => { });
        }
        const now = this.syncClock();
        if (this.playEndSec < now) {
            this.playEndSec = now;
        }
        if (this.scheduledEndSec < now) {
            this.scheduledEndSec = now;
        }
    }

    // javax.sound.sampled.DataLine.stop()V
    override stop(): void {
        this.running = false;
        this.pendingFrames = 0;
    }

    // javax.sound.sampled.DataLine.flush()V
    override flush(): void {
        this.out?.flush();
        const now = this.syncClock();
        this.playEndSec = now;
        this.scheduledEndSec = now;
        this.pendingFrames = 0;
    }

    // javax.sound.sampled.DataLine.drain()V
    override drain(): void {
        this.flushPendingToAudio();
    }

    // javax.sound.sampled.Line.close()V
    override close(): void {
        this.running = false;
        this.opened = false;
        this.pendingFrames = 0;
        this.usingCtxClock = false;
        this.out?.close();
        this.out = null;
        if (this.ctx) {
            const c = this.ctx;
            this.ctx = null;
            void c.close().catch(() => { });
        }
    }

    // javax.sound.sampled.DataLine.available()I
    override available(): number {
        if (!this.opened) {
            return 0;
        }
        const now = this.syncClock();
        const sampleRate = this.getSampleRate();
        const bytesPerFrame = this.getBytesPerFrame();
        const cap = this.getCapacityBytes();
        const queuedFrames = this.out?.queuedFrames() ?? null;
        if (queuedFrames !== null) {
            return Math.max(0, cap - Math.round(queuedFrames) * bytesPerFrame) | 0;
        }
        const queuedSec = Math.max(0, this.playEndSec - now);
        const queuedBytes = Math.round(queuedSec * sampleRate) * bytesPerFrame;
        return Math.max(0, cap - queuedBytes) | 0;
    }

    // Grows the pending PCM storage of javax.sound.sampled.SourceDataLine.
    private ensurePendingCapacity(neededFrames: number): void {
        if (neededFrames <= this.pendingL.length) {
            return;
        }
        const nextCap = Math.max(neededFrames, this.pendingL.length * 2);
        const nextL = new Float32Array(nextCap);
        const nextR = new Float32Array(nextCap);
        nextL.set(this.pendingL.subarray(0, this.pendingFrames));
        nextR.set(this.pendingR.subarray(0, this.pendingFrames));
        this.pendingL = nextL;
        this.pendingR = nextR;
    }

    // Submits the pending javax.sound.sampled.SourceDataLine frames to the audio output.
    private flushPendingToAudio(): void {
        const frames = this.pendingFrames;
        if (frames <= 0) {
            return;
        }
        this.pendingFrames = 0;

        const ctx = this.ctx;
        if (!ctx || ctx.state !== 'running') {
            return;
        }

        const sampleRate = this.getSampleRate();
        const channels = this.getChannels();
        const audioBuf = ctx.createBuffer(channels, frames, sampleRate);
        audioBuf.getChannelData(0).set(this.pendingL.subarray(0, frames));
        if (channels > 1) {
            audioBuf.getChannelData(1).set(this.pendingR.subarray(0, frames));
        }

        const now = ctx.currentTime;
        const maxBufSec = this.getCapacityBytes() / (sampleRate * this.getBytesPerFrame()) + 0.5;
        if (this.scheduledEndSec < now + 0.005) {
            this.scheduledEndSec = now + 0.04;
        } else if (this.scheduledEndSec > now + maxBufSec) {
            this.scheduledEndSec = now + 0.08;
        }

        const src = ctx.createBufferSource();
        src.buffer = audioBuf;
        src.connect(ctx.destination);
        src.start(this.scheduledEndSec);
        this.scheduledEndSec += audioBuf.duration;
        this.playEndSec = this.scheduledEndSec;
    }

    // javax.sound.sampled.SourceDataLine.write([BII)I
    write(buf: Int8Array | null, off: number, len: number): number {
        if (!buf || !this.opened || !this.running) {
            return 0;
        }
        const count = Math.min(len | 0, buf.length - (off | 0));
        if (count <= 0) {
            return 0;
        }

        const now = this.syncClock();
        const sampleRate = this.getSampleRate();
        const channels = this.getChannels();
        const bigEndian = this.format?.bigEndian ?? false;
        const bytesPerFrame = channels * 2;
        const frames = Math.floor(count / bytesPerFrame);
        if (frames <= 0) {
            return 0;
        }

        const durationSec = frames / sampleRate;
        if (this.playEndSec < now) {
            this.playEndSec = now;
        }
        this.playEndSec += durationSec;

        if (this.out !== null) {
            if (this.out.playing()) {
                this.out.write(toStereoFloats(buf, off | 0, frames, channels, bigEndian));
            }
            return (frames * bytesPerFrame) | 0;
        }

        const ctx = this.ctx;
        if (!ctx || ctx.state !== 'running') {
            return (frames * bytesPerFrame) | 0;
        }

        this.ensurePendingCapacity(this.pendingFrames + frames);
        const dstL = this.pendingL;
        const dstR = this.pendingR;
        let outIdx = this.pendingFrames;
        let p = off | 0;
        const scale = 1 / 32768;

        for (let i = 0; i < frames; i++) {
            const s0 = bigEndian
                ? (buf[p] << 8) | (buf[p + 1] & 0xff)
                : (buf[p + 1] << 8) | (buf[p] & 0xff);
            dstL[outIdx] = ((s0 << 16) >> 16) * scale;
            p += 2;
            if (channels > 1) {
                const s1 = bigEndian
                    ? (buf[p] << 8) | (buf[p + 1] & 0xff)
                    : (buf[p + 1] << 8) | (buf[p] & 0xff);
                dstR[outIdx] = ((s1 << 16) >> 16) * scale;
                p += 2;
            }
            outIdx++;
        }
        this.pendingFrames = outIdx;

        if (
            this.pendingFrames >= SourceDataLine.COALESCE_FRAMES ||
            this.scheduledEndSec - now < 0.06
        ) {
            this.flushPendingToAudio();
        }

        return (frames * bytesPerFrame) | 0;
    }
}

/** 16-bit PCM frames as interleaved stereo floats (mono is doubled). */
function toStereoFloats(buf: Int8Array, off: number, frames: number, channels: number, bigEndian: boolean): Float32Array {
    const out = new Float32Array(frames * 2);
    const scale = 1 / 32768;
    let p = off;
    for (let i = 0; i < frames; i++) {
        const s0 = bigEndian ? (buf[p] << 8) | (buf[p + 1] & 0xff) : (buf[p + 1] << 8) | (buf[p] & 0xff);
        const l = ((s0 << 16) >> 16) * scale;
        p += 2;
        let r = l;
        if (channels > 1) {
            const s1 = bigEndian ? (buf[p] << 8) | (buf[p + 1] & 0xff) : (buf[p + 1] << 8) | (buf[p] & 0xff);
            r = ((s1 << 16) >> 16) * scale;
            p += 2;
        }
        out[i * 2] = l;
        out[i * 2 + 1] = r;
    }
    return out;
}

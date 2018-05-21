// Copied by rs-lazarus from its std/src/natives/midi.ts into the Old School RuneScape (rev 171)
// client (built 2018-05-21), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { wasmBytes as wasmAsset } from '../jvm/wasmAsset';

/** How long a song fades out, and the next in, when one replaces another (no click, no audible fade). */
const SWITCH_FADE_SEC = 0.025;

interface TinyMidiExports {
    memory: WebAssembly.Memory;
    _initialize(): void;
    wasm_malloc(size: number): number;
    wasm_free(ptr: number): void;
    sf2_packed_ptr?(): number;
    sf2_packed_len?(): number;
    tsf_load_memory(ptr: number, len: number): number;
    tsf_close(tsf: number): void;
    tsf_reset(tsf: number): void;
    tsf_set_output(tsf: number, mode: number, sampleRate: number, gainDb: number): void;
    tsf_channel_set_bank_preset(tsf: number, channel: number, bank: number, preset: number): number;
    tml_load_memory(ptr: number, len: number): number;
    tml_free(msg: number): void;
    midi_render(
        tsf: number,
        msg: number,
        channels: number,
        sampleRate: number,
        outBuf: number,
        outBufBytes: number,
        msecPtr: number,
    ): number;
}

/**
 * Drop-in WASM MIDI synthesizer (`tinymidipcm.wasm` = TinySoundFont + TinyMidiLoader)
 * for RuneScape 2004–2005 clients (revs 225–289) whose music played via the browser host.
 */
export class TinyMidiWasm {
    private exports: TinyMidiExports | null = null;
    private tsfPtr = 0;
    private sf2BufPtr = 0;
    private midiBufPtr = 0;
    private tmlHeadPtr = 0;
    private pcmBufPtr = 0;
    private msecPtr = 0;
    private renderTimer: ReturnType<typeof setTimeout> | null = null;
    private readonly sampleRate = 22050;
    private readonly channels = 2;
    // 102400 bytes = 12800 stereo float32 frames (~0.58s per chunk at 22050 Hz)
    private readonly chunkBytes = 102400;

    private activeSources: AudioBufferSourceNode[] = [];
    private nextStartTime = 0;
    /** the volume (`setVolume`), which every song plays through */
    private gainNode: GainNode | null = null;
    /** the playing song's own gain, under the volume: it fades the song in and out */
    private songGain: GainNode | null = null;
    private currentGain = 0.25;
    private initPromise: Promise<boolean> | null = null;
    private ready = false;

    constructor(
        private readonly wasmUrl = '/wasm/tinymidipcm.wasm',
        private readonly soundfontUrls: readonly string[] = [
            '/SCC1_Florestan.sf2',
            '/wasm/SCC1_Florestan.sf2',
        ],
    ) {
    }

    async init(): Promise<boolean> {
        if (this.ready) {
            return true;
        }
        if (this.initPromise !== null) {
            return this.initPromise;
        }
        this.initPromise = this.initInternal();
        return this.initPromise;
    }

    private async initInternal(): Promise<boolean> {
        if (typeof WebAssembly === 'undefined') {
            return false;
        }
        try {
            const wasmBytes = await wasmAsset(this.wasmUrl);
            if (wasmBytes === null) {
                return false;
            }

            let memory: WebAssembly.Memory | null = null;
            const imports = {
                wasi_snapshot_preview1: {
                    random_get(buf: number, len: number): number {
                        if (memory === null) {
                            return 0;
                        }
                        const view = new Uint8Array(memory.buffer, buf, len);
                        if (typeof crypto !== 'undefined' && crypto.getRandomValues) {
                            crypto.getRandomValues(view);
                        } else {
                            view.fill(0);
                        }
                        return 0;
                    },
                },
            };

            const { instance } = await WebAssembly.instantiate(wasmBytes, imports);
            const exp = instance.exports as unknown as TinyMidiExports;
            memory = exp.memory;
            exp._initialize();
            this.exports = exp;

            this.pcmBufPtr = exp.wasm_malloc(this.chunkBytes);
            this.msecPtr = exp.wasm_malloc(8);

            // Decode SoundFont baked into `tinymidipcm.wasm` (LSF2 = deflated SF2 metadata +
            // 48 kHz mono Ogg/Opus `smpl` PCM), or fall back to fetching an external `.sf2`.
            let sf2Bytes: Uint8Array | null = null;
            const packedLen = exp.sf2_packed_len ? exp.sf2_packed_len() >>> 0 : 0;
            const packedPtr = packedLen > 0 && exp.sf2_packed_ptr ? exp.sf2_packed_ptr() >>> 0 : 0;
            if (packedLen >= 24 && packedPtr !== 0) {
                const packed = new Uint8Array(exp.memory.buffer, packedPtr, packedLen).slice();
                sf2Bytes = await unpackBakedSoundFont(packed);
            }
            if (sf2Bytes === null || sf2Bytes.length === 0) {
                for (const url of this.soundfontUrls) {
                    try {
                        const r = await fetch(url, { credentials: 'same-origin' });
                        if (r.ok) {
                            sf2Bytes = new Uint8Array(await r.arrayBuffer());
                            break;
                        }
                    } catch {
                        // Try next candidate URL
                    }
                }
            }
            if (sf2Bytes === null || sf2Bytes.length === 0) {
                return false;
            }

            this.sf2BufPtr = exp.wasm_malloc(sf2Bytes.length);
            new Uint8Array(exp.memory.buffer, this.sf2BufPtr, sf2Bytes.length).set(sf2Bytes);
            this.tsfPtr = exp.tsf_load_memory(this.sf2BufPtr, sf2Bytes.length);
            if (this.tsfPtr === 0) {
                return false;
            }
            // TSF_STEREO_INTERLEAVED = 0
            exp.tsf_set_output(this.tsfPtr, 0, this.sampleRate, 0.0);
            this.ready = true;
            return true;
        } catch {
            return false;
        }
    }

    private ensureGain(ctx: AudioContext): GainNode {
        if (this.gainNode === null || this.gainNode.context !== ctx) {
            this.gainNode = ctx.createGain();
            this.gainNode.gain.setValueAtTime(this.currentGain, ctx.currentTime);
            this.gainNode.connect(ctx.destination);
        }
        return this.gainNode;
    }

    setVolume(gain: number, ctx: AudioContext | null): void {
        const clamped = Math.max(0, Math.min(1, gain));
        this.currentGain = clamped;
        if (ctx && this.gainNode && this.gainNode.context === ctx) {
            this.gainNode.gain.setTargetAtTime(clamped, ctx.currentTime, 0.03);
        }
    }

    /**
     * Stops the song: it fades out on its own gain (over 0.35 s with `fade`, else a few
     * milliseconds, as stopping a waveform mid-cycle clicks), then its sources stop.
     */
    stop(ctx: AudioContext | null, fade = false): void {
        if (this.renderTimer !== null) {
            clearTimeout(this.renderTimer);
            this.renderTimer = null;
        }
        const sources = this.activeSources;
        this.activeSources = [];
        const song = this.songGain;
        this.songGain = null;
        const stopAll = () => {
            for (const s of sources) {
                try {
                    s.stop();
                } catch {
                    // Already ended
                }
            }
            song?.disconnect();
        };
        if (sources.length === 0 || !ctx || song === null || song.context !== ctx) {
            stopAll();
            return;
        }
        const fadeSec = fade ? 0.35 : SWITCH_FADE_SEC;
        const now = ctx.currentTime;
        const param = song.gain as AudioParam & { cancelAndHoldAtTime?: (t: number) => AudioParam };
        if (typeof param.cancelAndHoldAtTime === 'function') {
            param.cancelAndHoldAtTime(now);
        } else {
            param.cancelScheduledValues(now);
            param.setValueAtTime(param.value, now);
        }
        param.linearRampToValueAtTime(0, now + fadeSec);
        setTimeout(stopAll, fadeSec * 1000 + 30);
    }

    async play(midiBytes: Uint8Array, ctx: AudioContext, gain: number, fade = false): Promise<void> {
        const ok = await this.init();
        if (!ok || this.exports === null || this.tsfPtr === 0) {
            return;
        }

        // the previous song fades out on its own gain while this one starts on a new one
        this.stop(ctx, false);
        const exp = this.exports;
        const g = this.ensureGain(ctx);
        this.currentGain = Math.max(0, Math.min(1, gain));
        const now = ctx.currentTime;
        g.gain.cancelScheduledValues(now);
        g.gain.setTargetAtTime(this.currentGain, now, 0.01);
        const song = ctx.createGain();
        song.connect(g);
        this.songGain = song;
        const startAt = now + 0.05;
        song.gain.setValueAtTime(0, startAt);
        song.gain.linearRampToValueAtTime(1, startAt + (fade ? 0.6 : SWITCH_FADE_SEC));

        // Reset synth state and configure percussion channel 9 (bank 128, preset 0)
        new DataView(exp.memory.buffer).setFloat64(this.msecPtr, 0, true);
        exp.tsf_reset(this.tsfPtr);
        exp.tsf_channel_set_bank_preset(this.tsfPtr, 9, 128, 0);

        if (this.tmlHeadPtr !== 0) {
            exp.tml_free(this.tmlHeadPtr);
            this.tmlHeadPtr = 0;
        }
        if (this.midiBufPtr !== 0) {
            exp.wasm_free(this.midiBufPtr);
            this.midiBufPtr = 0;
        }
        this.midiBufPtr = exp.wasm_malloc(midiBytes.length);
        new Uint8Array(exp.memory.buffer, this.midiBufPtr, midiBytes.length).set(midiBytes);

        let msgPtr = exp.tml_load_memory(this.midiBufPtr, midiBytes.length);
        if (msgPtr === 0) {
            return;
        }
        this.tmlHeadPtr = msgPtr;

        this.nextStartTime = startAt;
        const framesPerChunk = this.chunkBytes / (this.channels * 4);
        const scheduleStep = () => {
            if (this.exports === null || msgPtr === 0) {
                return;
            }
            // Keep ~1.5 seconds buffered ahead of playback cursor
            while (msgPtr !== 0 && this.nextStartTime - ctx.currentTime < 1.5) {
                msgPtr = exp.midi_render(
                    this.tsfPtr,
                    msgPtr,
                    this.channels,
                    this.sampleRate,
                    this.pcmBufPtr,
                    this.chunkBytes,
                    this.msecPtr,
                );
                const interleaved = new Float32Array(
                    exp.memory.buffer,
                    this.pcmBufPtr,
                    framesPerChunk * this.channels,
                );
                const audioBuf = ctx.createBuffer(this.channels, framesPerChunk, this.sampleRate);
                const left = audioBuf.getChannelData(0);
                const right = audioBuf.getChannelData(1);
                for (let i = 0; i < framesPerChunk; i++) {
                    left[i] = interleaved[i * 2];
                    right[i] = interleaved[i * 2 + 1];
                }
                const src = ctx.createBufferSource();
                src.buffer = audioBuf;
                src.connect(song);
                if (this.nextStartTime < ctx.currentTime) {
                    this.nextStartTime = ctx.currentTime + 0.02;
                }
                src.start(this.nextStartTime);
                this.nextStartTime += audioBuf.duration;
                this.activeSources.push(src);
                src.onended = () => {
                    const idx = this.activeSources.indexOf(src);
                    if (idx !== -1) {
                        this.activeSources.splice(idx, 1);
                    }
                };
            }
            if (msgPtr !== 0) {
                this.renderTimer = setTimeout(scheduleStep, 200);
            } else {
                this.renderTimer = null;
            }
        };

        scheduleStep();
    }
}

/**
 * Reconstructs a full SoundFont2 (`.sf2`) buffer from a baked `LSF2` payload:
 *   [0..4]   "LSF2"
 *   [4..8]   totalSf2Len (u32 LE)
 *   [8..12]  smplDataOff (u32 LE)
 *   [12..16] smplByteLen (u32 LE)
 *   [16..20] metaDeflateLen (u32 LE)
 *   [20..24] opusOggLen (u32 LE)
 *   [24..]   raw-deflated (prefix || suffix) followed by 48 kHz mono Ogg/Opus `smpl` audio.
 */
async function unpackBakedSoundFont(packed: Uint8Array<ArrayBuffer>): Promise<Uint8Array | null> {
    if (
        packed.byteLength < 24 ||
        packed[0] !== 0x4c ||
        packed[1] !== 0x53 ||
        packed[2] !== 0x46 ||
        packed[3] !== 0x32
    ) {
        return null;
    }
    const dv = new DataView(packed.buffer, packed.byteOffset, packed.byteLength);
    const totalSf2Len = dv.getUint32(4, true);
    const smplDataOff = dv.getUint32(8, true);
    const smplByteLen = dv.getUint32(12, true);
    const metaDeflateLen = dv.getUint32(16, true);
    const opusOggLen = dv.getUint32(20, true);
    if (24 + metaDeflateLen + opusOggLen > packed.byteLength) {
        return null;
    }

    const metaDeflate = packed.slice(24, 24 + metaDeflateLen);
    const opusOgg = packed.slice(24 + metaDeflateLen, 24 + metaDeflateLen + opusOggLen);

    const OfflineCtx =
        (globalThis as unknown as {
            OfflineAudioContext?: typeof OfflineAudioContext;
            webkitOfflineAudioContext?: typeof OfflineAudioContext;
        }).OfflineAudioContext ??
        (globalThis as unknown as { webkitOfflineAudioContext?: typeof OfflineAudioContext })
            .webkitOfflineAudioContext;
    if (!OfflineCtx || typeof DecompressionStream === 'undefined') {
        return null;
    }

    const [metaBuf, decodedAudio] = await Promise.all([
        new Response(
            new Blob([metaDeflate]).stream().pipeThrough(new DecompressionStream('deflate-raw')),
        ).arrayBuffer(),
        // Decode at 48 kHz (Opus's native rate) so sample indices match `shdr` 1:1 with zero resampling.
        new OfflineCtx(1, 1, 48000).decodeAudioData(opusOgg.buffer),
    ]);

    const meta = new Uint8Array(metaBuf);
    const sf2 = new Uint8Array(totalSf2Len);
    sf2.set(meta.subarray(0, smplDataOff), 0);
    sf2.set(meta.subarray(smplDataOff), smplDataOff + smplByteLen);

    const pcm = decodedAudio.getChannelData(0);
    const sampleCount = Math.min(pcm.length, smplByteLen >>> 1);
    let outIdx = smplDataOff;
    for (let i = 0; i < sampleCount; i++) {
        let s = Math.round(pcm[i] * 32768);
        if (s > 32767) s = 32767;
        else if (s < -32768) s = -32768;
        sf2[outIdx++] = s & 0xff;
        sf2[outIdx++] = (s >> 8) & 0xff;
    }
    return sf2;
}

// Copied by rs-lazarus from its std/src/web/audio.ts into the Old School RuneScape (rev 220) client
// (built 2024-02-01), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { readVirtualFile as readIdbFile } from './virtual-fs';
import { opfsActive, opfsReadWhole } from './opfs-fs';
import { AudioCommand, PageMessage, pageLink, type SignlinkAudioCommand } from './page-link';
import { TinyMidiWasm } from '../natives/midi';

function readVirtualFile(path: string): Int8Array | undefined {
    // sound scratch files stay in memory (see `isEphemeralAudioScratch`)
    return readIdbFile(path) ?? (opfsActive() ? opfsReadWhole(path) : undefined);
}

/**
 * Adapter connecting an old-rev `sign/signlink` class (revs 225–289) to the browser
 * Web Audio + TinySoundFont WASM playback bridge.
 *
 * In 2004–2005 RuneScape, the applet did not play audio inside Java -- instead,
 * `signlink` saved `.mid` / `.wav` files to disk and published `midi`, `midivol`,
 * `midifade`, `wave`, and `wavevol` static fields for the hosting web page to poll.
 */
export interface SignlinkAudioAdapter {
    getMidi(): string | null;
    clearMidi(): void;
    getMidiVol(): number;
    getMidiFade(): number;
    getWave(): string | null;
    clearWave(): void;
    getWaveVol(): number;
}

/**
 * Converts RuneScape 225–289 DirectSound-style centibel volume (`0`, `-400`, `-800`, `-1200`)
 * directly into a linear Web Audio gain factor (`1.0`, `0.63`, `0.40`, `0.25`).
 */
function centibelToGain(vol: number): number {
    if (vol <= -2000) return 0;
    const db = vol / 100;
    return Math.max(0, Math.min(1, Math.pow(10, db / 20)));
}

/**
 * Plays what an old client's signlink asks for (MIDI music, WAV effects) on the page's
 * AudioContext. A worker-hosted client sends it the commands; one on the main thread calls it.
 */
export class SignlinkAudioPlayer {
    private ctx: AudioContext | null = null;
    private waveGain: GainNode | null = null;
    private midiPlayer: TinyMidiWasm;
    private pendingMidi: { bytes: Uint8Array; vol: number; fade: boolean } | null = null;

    constructor(soundfontUrls?: readonly string[]) {
        this.midiPlayer = new TinyMidiWasm('/wasm/tinymidipcm.wasm', soundfontUrls);
    }

    /** Sets the soundfonts, before anything has played. */
    useSoundfonts(soundfontUrls: readonly string[]): void {
        this.midiPlayer = new TinyMidiWasm('/wasm/tinymidipcm.wasm', soundfontUrls);
    }

    /** The context to play on, once a user gesture has it running. */
    setContext(ctx: AudioContext): void {
        if (this.ctx !== ctx) {
            this.ctx = ctx;
            this.waveGain = ctx.createGain();
            this.waveGain.connect(ctx.destination);
        }
        if (this.pendingMidi !== null && ctx.state === 'running') {
            const p = this.pendingMidi;
            this.pendingMidi = null;
            void this.midiPlayer.play(p.bytes, ctx, centibelToGain(p.vol), p.fade);
        }
    }

    private running(): AudioContext | null {
        return this.ctx !== null && this.ctx.state === 'running' ? this.ctx : null;
    }

    handle(cmd: SignlinkAudioCommand): void {
        switch (cmd.kind) {
            case AudioCommand.Init:
                this.useSoundfonts(cmd.soundfonts);
                return;
            case AudioCommand.MidiStop:
                this.pendingMidi = null;
                this.midiPlayer.stop(this.ctx, cmd.fade);
                return;
            case AudioCommand.MidiVolume:
                if (this.pendingMidi) {
                    this.pendingMidi.vol = cmd.vol;
                }
                this.midiPlayer.setVolume(centibelToGain(cmd.vol), this.ctx);
                return;
            case AudioCommand.Midi: {
                const ctx = this.running();
                if (ctx !== null) {
                    this.pendingMidi = null;
                    void this.midiPlayer.play(cmd.bytes, ctx, centibelToGain(cmd.vol), cmd.fade);
                } else {
                    // Remember until the first user gesture unlocks Web Audio autoplay policy
                    this.pendingMidi = { bytes: cmd.bytes, vol: cmd.vol, fade: cmd.fade };
                }
                return;
            }
            case AudioCommand.WaveVolume:
                return;
            case AudioCommand.Wave: {
                const ctx = this.running();
                if (ctx === null) {
                    return;
                }
                const gain = this.waveGain;
                gain?.gain.setValueAtTime(centibelToGain(cmd.vol), ctx.currentTime);
                void ctx
                    .decodeAudioData(cmd.bytes.buffer.slice(cmd.bytes.byteOffset, cmd.bytes.byteOffset + cmd.bytes.byteLength) as ArrayBuffer)
                    .then((buf) => {
                        const src = ctx.createBufferSource();
                        src.buffer = buf;
                        src.connect(gain ?? ctx.destination);
                        src.start();
                    })
                    .catch(() => {
                        // Ignore malformed or unsupported WAV chunks
                    });
                return;
            }
        }
    }

    stop(): void {
        this.midiPlayer.stop(this.ctx, false);
    }
}

/**
 * Polls an old client's signlink audio fields (~20 Hz, as the 2004 host page did) and plays
 * what they ask for: on the page's AudioContext when the client runs on the main thread, or by
 * sending the commands to the page when it runs in a worker.
 */
export class SignlinkAudioBridge {
    private pollTimer: ReturnType<typeof setInterval> | null = null;
    private send: (cmd: SignlinkAudioCommand) => void = () => { };
    private local: SignlinkAudioPlayer | null = null;

    constructor(
        private readonly adapter: SignlinkAudioAdapter,
        private readonly soundfontUrls?: readonly string[],
    ) {
    }

    start(): void {
        const sink = openAudioSink(this.soundfontUrls);
        if (sink === null) {
            return;
        }
        this.send = sink.send;
        this.local = sink.local;
        this.pollTimer = setInterval(() => this.poll(), 50);
    }

    stop(): void {
        if (this.pollTimer !== null) {
            clearInterval(this.pollTimer);
            this.pollTimer = null;
        }
        this.local?.stop();
        if (this.local === null) {
            this.send({ kind: AudioCommand.MidiStop, fade: false });
        }
    }

    private poll(): void {
        // 1. Check MIDI command (`stop`, `voladjust`, or path to `jingleN.mid`)
        const midi = this.adapter.getMidi();
        if (midi !== null) {
            this.adapter.clearMidi();
            const vol = this.adapter.getMidiVol();
            const fade = this.adapter.getMidiFade() !== 0;
            if (midi === 'stop') {
                this.send({ kind: AudioCommand.MidiStop, fade });
            } else if (midi === 'voladjust') {
                this.send({ kind: AudioCommand.MidiVolume, vol });
            } else {
                const raw = readVirtualFile(midi);
                if (raw && raw.length > 0) {
                    this.send({ kind: AudioCommand.Midi, bytes: toBytes(raw), vol, fade });
                }
            }
        }

        // 2. Check WAV sound effect (`soundN.wav`)
        const wave = this.adapter.getWave();
        if (wave !== null) {
            this.adapter.clearWave();
            const raw = readVirtualFile(wave);
            if (raw && raw.length > 0) {
                this.send({ kind: AudioCommand.Wave, bytes: toBytes(raw), vol: this.adapter.getWaveVol() });
            }
        }
    }
}

function toBytes(raw: Int8Array): Uint8Array {
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw[i] & 0xff;
    return bytes;
}

/** Where polled audio commands go: to the page when the client runs in a worker, else to a player here. */
function openAudioSink(
    soundfontUrls?: readonly string[],
): { send: (cmd: SignlinkAudioCommand) => void; local: SignlinkAudioPlayer | null } | null {
    const link = pageLink();
    if (link !== null) {
        const send = (cmd: SignlinkAudioCommand) =>
            link.post({ t: PageMessage.SignlinkAudio, cmd }, 'bytes' in cmd ? [cmd.bytes.buffer] : []);
        if (soundfontUrls !== undefined) send({ kind: AudioCommand.Init, soundfonts: soundfontUrls });
        return { send, local: null };
    }
    if (typeof window === 'undefined') return null;
    const AudioCtx =
        window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return null;
    const player = new SignlinkAudioPlayer(soundfontUrls);
    let ctx: AudioContext | null = null;
    const unlock = () => {
        ctx ??= new AudioCtx({ sampleRate: 22050 });
        const c = ctx;
        if (c.state === 'suspended') {
            void c.resume().then(() => player.setContext(c)).catch(() => {});
        } else {
            player.setContext(c);
        }
    };
    window.addEventListener('pointerdown', unlock, { passive: true });
    window.addEventListener('keydown', unlock, { passive: true });
    window.addEventListener('touchstart', unlock, { passive: true });
    document.addEventListener('visibilitychange', () => {
        if (!document.hidden && ctx && ctx.state === 'suspended') {
            void ctx.resume().catch(() => {});
        }
    });
    return { send: (cmd) => player.handle(cmd), local: player };
}

/**
 * The calls the RuneScape 2 beta (186) applet answers for its page, which played its music: the
 * song to play and a jingle to play over it, each as a gzipped MIDI file name (`scape_main.mid.gz`),
 * `none` when nothing changed, or `null.mid.gz` to stop.
 */
export interface AppletTuneAdapter {
    getTune(): string;
    getJingle(): string;
    /** How long the jingle plays before the song comes back, in milliseconds. */
    getJingleLength(): number;
    /** The URL the file names are relative to: the applet's code base. */
    getCodeBase(): string | null;
}

const STOP_TUNE = 'null.mid.gz';

/**
 * Polls a beta applet's tune calls (see {@link AppletTuneAdapter}) as its page did, fetches the
 * files from the code base and plays them: a jingle pauses the song, which starts again after it.
 */
export class AppletTuneBridge {
    private pollTimer: ReturnType<typeof setInterval> | null = null;
    private resumeTimer: ReturnType<typeof setTimeout> | null = null;
    private send: (cmd: SignlinkAudioCommand) => void = () => { };
    private local: SignlinkAudioPlayer | null = null;
    /** The song playing, to start again after a jingle. */
    private tune: Uint8Array | null = null;
    /** Count the requests, so a slow fetch never plays over a later one. */
    private tuneRequest = 0;
    private jingleRequest = 0;

    /** `sendTo`: where the commands go, by default the page or a player on this one. */
    constructor(
        private readonly adapter: AppletTuneAdapter,
        private readonly soundfontUrls?: readonly string[],
        private readonly sendTo?: (cmd: SignlinkAudioCommand) => void,
    ) {
    }

    start(): void {
        if (this.sendTo !== undefined) {
            this.send = this.sendTo;
        } else {
            const sink = openAudioSink(this.soundfontUrls);
            if (sink === null) {
                return;
            }
            this.send = sink.send;
            this.local = sink.local;
        }
        this.pollTimer = setInterval(() => this.poll(), 50);
    }

    stop(): void {
        if (this.pollTimer !== null) {
            clearInterval(this.pollTimer);
            this.pollTimer = null;
        }
        this.cancelResume();
        this.local?.stop();
        if (this.local === null) {
            this.send({ kind: AudioCommand.MidiStop, fade: false });
        }
    }

    private poll(): void {
        const tune = this.adapter.getTune();
        if (tune === STOP_TUNE) {
            this.tuneRequest++;
            this.jingleRequest++;
            this.tune = null;
            this.cancelResume();
            this.send({ kind: AudioCommand.MidiStop, fade: true });
        } else if (tune !== 'none') {
            const request = ++this.tuneRequest;
            void this.fetchMidi(tune).then((bytes) => {
                if (bytes === null || request !== this.tuneRequest) {
                    return;
                }
                this.tune = bytes;
                // during a jingle the song waits for it to end
                if (this.resumeTimer === null) {
                    this.play(bytes);
                }
            });
        }

        const jingle = this.adapter.getJingle();
        if (jingle !== 'none' && jingle !== STOP_TUNE) {
            const length = this.adapter.getJingleLength();
            const request = ++this.jingleRequest;
            void this.fetchMidi(jingle).then((bytes) => {
                if (bytes === null || request !== this.jingleRequest) {
                    return;
                }
                this.cancelResume();
                this.play(bytes);
                this.resumeTimer = setTimeout(() => {
                    this.resumeTimer = null;
                    if (this.tune !== null) {
                        this.play(this.tune);
                    }
                }, length);
            });
        }
    }

    private play(bytes: Uint8Array): void {
        // the page link transfers what it sends, and the song is kept to play again
        this.send({ kind: AudioCommand.Midi, bytes: bytes.slice(), vol: 0, fade: false });
    }

    private cancelResume(): void {
        if (this.resumeTimer !== null) {
            clearTimeout(this.resumeTimer);
            this.resumeTimer = null;
        }
    }

    private async fetchMidi(name: string): Promise<Uint8Array | null> {
        try {
            const base = this.adapter.getCodeBase();
            const url = base === null ? name : new URL(name, base).href;
            const resp = await fetch(url);
            if (!resp.ok) {
                return null;
            }
            const bytes = new Uint8Array(await resp.arrayBuffer());
            // a server may send the file with `Content-Encoding: gzip`, which fetch already undid
            if (bytes.length < 2 || bytes[0] !== 0x1f || bytes[1] !== 0x8b) {
                return bytes;
            }
            const midi = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'));
            return new Uint8Array(await new Response(midi).arrayBuffer());
        } catch {
            return null;
        }
    }
}

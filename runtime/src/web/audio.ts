import { readVirtualFile as readIdbFile } from './virtual-fs';
import { opfsActive, opfsReadWhole } from './opfs-fs';
import { pageLink, type SignlinkAudioCommand } from './page-link';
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
            case 'init':
                this.useSoundfonts(cmd.soundfonts);
                return;
            case 'midi-stop':
                this.pendingMidi = null;
                this.midiPlayer.stop(this.ctx, cmd.fade);
                return;
            case 'midi-volume':
                if (this.pendingMidi) this.pendingMidi.vol = cmd.vol;
                this.midiPlayer.setVolume(centibelToGain(cmd.vol), this.ctx);
                return;
            case 'midi': {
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
            case 'wave-volume':
                return;
            case 'wave': {
                const ctx = this.running();
                if (ctx === null) return;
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
    private send: (cmd: SignlinkAudioCommand) => void = () => {};
    private local: SignlinkAudioPlayer | null = null;

    constructor(
        private readonly adapter: SignlinkAudioAdapter,
        private readonly soundfontUrls?: readonly string[],
    ) {}

    start(): void {
        const link = pageLink();
        if (link !== null) {
            this.send = (cmd) =>
                link.post({ t: 'signlink-audio', cmd }, 'bytes' in cmd ? [cmd.bytes.buffer] : []);
            if (this.soundfontUrls !== undefined) this.send({ kind: 'init', soundfonts: this.soundfontUrls });
        } else {
            if (typeof window === 'undefined') return;
            const AudioCtx =
                window.AudioContext ??
                (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
            if (!AudioCtx) return;
            const player = new SignlinkAudioPlayer(this.soundfontUrls);
            this.local = player;
            this.send = (cmd) => player.handle(cmd);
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
        }
        this.pollTimer = setInterval(() => this.poll(), 50);
    }

    stop(): void {
        if (this.pollTimer !== null) {
            clearInterval(this.pollTimer);
            this.pollTimer = null;
        }
        this.local?.stop();
        if (this.local === null) this.send({ kind: 'midi-stop', fade: false });
    }

    private poll(): void {
        // 1. Check MIDI command (`stop`, `voladjust`, or path to `jingleN.mid`)
        const midi = this.adapter.getMidi();
        if (midi !== null) {
            this.adapter.clearMidi();
            const vol = this.adapter.getMidiVol();
            const fade = this.adapter.getMidiFade() !== 0;
            if (midi === 'stop') {
                this.send({ kind: 'midi-stop', fade });
            } else if (midi === 'voladjust') {
                this.send({ kind: 'midi-volume', vol });
            } else {
                const raw = readVirtualFile(midi);
                if (raw && raw.length > 0) {
                    this.send({ kind: 'midi', bytes: toBytes(raw), vol, fade });
                }
            }
        }

        // 2. Check WAV sound effect (`soundN.wav`)
        const wave = this.adapter.getWave();
        if (wave !== null) {
            this.adapter.clearWave();
            const raw = readVirtualFile(wave);
            if (raw && raw.length > 0) {
                this.send({ kind: 'wave', bytes: toBytes(raw), vol: this.adapter.getWaveVol() });
            }
        }
    }
}

function toBytes(raw: Int8Array): Uint8Array {
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw[i] & 0xff;
    return bytes;
}

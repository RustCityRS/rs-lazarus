// Copied by rs-lazarus from its std/src/javax/sound/sampled/AudioFormat.ts into the Old School
// RuneScape (rev 117) client (built 2016-06-22), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// javax.sound.sampled.AudioFormat
export class AudioFormat {
    // javax.sound.sampled.AudioFormat.sampleRate:F
    public readonly sampleRate: number;
    // javax.sound.sampled.AudioFormat.sampleSizeInBits:I
    public readonly sampleSizeInBits: number;
    // javax.sound.sampled.AudioFormat.channels:I
    public readonly channels: number;
    public readonly signed: boolean;
    // javax.sound.sampled.AudioFormat.bigEndian:Z
    public readonly bigEndian: boolean;

    // javax.sound.sampled.AudioFormat.<init>(FIIZZ)V
    constructor(
        sampleRate: number,
        sampleSizeInBits: number,
        channels: number,
        signed: boolean,
        bigEndian: boolean,
    ) {
        this.sampleRate = sampleRate;
        this.sampleSizeInBits = sampleSizeInBits;
        this.channels = channels;
        this.signed = signed;
        this.bigEndian = bigEndian;
    }
}

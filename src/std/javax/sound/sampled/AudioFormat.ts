// Copied by rs-lazarus from its std/src/javax/sound/sampled/AudioFormat.ts into the RuneScape 2
// (rev 514) client (built 2008-10-14), decompiled to TypeScript on 2026-12-25. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// javax.sound.sampled.AudioFormat
export class AudioFormat {
    // javax.sound.sampled.AudioFormat.<init>(FIIZZ)V
    constructor(
        public readonly sampleRate: number,
        public readonly sampleSizeInBits: number,
        public readonly channels: number,
        public readonly signed: boolean,
        public readonly bigEndian: boolean,
    ) {}
}

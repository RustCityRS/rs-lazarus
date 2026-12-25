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

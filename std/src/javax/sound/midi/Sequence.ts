// javax.sound.midi.Sequence
export class Sequence {
    readonly bytes: Uint8Array;

    constructor(bytes: Uint8Array) {
        this.bytes = bytes;
    }
}

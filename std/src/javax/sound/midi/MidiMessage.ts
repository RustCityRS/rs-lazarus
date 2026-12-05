// javax.sound.midi.MidiMessage
export abstract class MidiMessage {
    protected data: Int8Array;
    protected length: number;

    // javax.sound.midi.MidiMessage.<init>([B)V
    protected constructor(data: Int8Array | null) {
        this.data = data ?? new Int8Array(0);
        this.length = this.data.length;
    }

    // javax.sound.midi.MidiMessage.getMessage()[B
    getMessage(): Int8Array {
        return this.data.slice(0, this.length);
    }

    // javax.sound.midi.MidiMessage.getLength()I
    getLength(): number {
        return this.length | 0;
    }

    // javax.sound.midi.MidiMessage.getStatus()I
    getStatus(): number {
        return this.length > 0 ? this.data[0] & 0xff : 0;
    }
}

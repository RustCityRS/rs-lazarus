// Copied by rs-lazarus from its std/src/javax/sound/midi/MidiMessage.ts into the RuneScape 2 (rev
// 445) client (built 2007-01-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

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

import { InvalidMidiDataException } from './InvalidMidiDataException';
import { MidiMessage } from './MidiMessage';

// javax.sound.midi.ShortMessage
export class ShortMessage extends MidiMessage {
    // javax.sound.midi.ShortMessage.<init>()V
    constructor() {
        super(new Int8Array([0x90, 0x40, 0x7f]));
    }

    // javax.sound.midi.ShortMessage.setMessage(I)V
    // javax.sound.midi.ShortMessage.setMessage(III)V
    // javax.sound.midi.ShortMessage.setMessage(IIII)V
    setMessage(a: number, b?: number, c?: number, d?: number): void {
        if (b === undefined) {
            const status = a & 0xff;
            if (a < 0x80 || a > 0xff) {
                throw new InvalidMidiDataException(`Invalid status byte: ${a}`);
            }
            this.data = new Int8Array([(status << 24) >> 24]);
            this.length = 1;
            return;
        }
        if (d === undefined) {
            const status = a;
            if (status < 0x80 || status > 0xff) {
                throw new InvalidMidiDataException(`Invalid status byte: ${status}`);
            }
            const data1 = b;
            const data2 = c ?? 0;
            this.data = new Int8Array([
                ((status & 0xff) << 24) >> 24,
                ((data1 & 0x7f) << 24) >> 24,
                ((data2 & 0x7f) << 24) >> 24,
            ]);
            this.length = 3;
            return;
        }
        const status = (a & 0xf0) | (b & 0x0f);
        this.data = new Int8Array([
            ((status & 0xff) << 24) >> 24,
            ((c! & 0x7f) << 24) >> 24,
            ((d & 0x7f) << 24) >> 24,
        ]);
        this.length = 3;
    }
}

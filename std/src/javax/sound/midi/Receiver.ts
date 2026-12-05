import type { MidiMessage } from './MidiMessage';

// javax.sound.midi.Receiver
export interface Receiver {
    // javax.sound.midi.Receiver.send(Ljavax/sound/midi/MidiMessage;J)V
    send(message: MidiMessage | null, timeStamp: bigint): void;
    // javax.sound.midi.Receiver.close()V
    close(): void;
}

import type { Receiver } from './Receiver';

// javax.sound.midi.Transmitter
export interface Transmitter {
    // javax.sound.midi.Transmitter.setReceiver(Ljavax/sound/midi/Receiver;)V
    setReceiver(receiver: Receiver | null): void;
    // javax.sound.midi.Transmitter.getReceiver()Ljavax/sound/midi/Receiver;
    getReceiver(): Receiver | null;
    // javax.sound.midi.Transmitter.close()V
    close(): void;
}

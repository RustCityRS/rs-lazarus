// Copied by rs-lazarus from its std/src/javax/sound/midi/MidiSystem.ts into the RuneScape 2 (rev
// 427) client (built 2006-08-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ByteArrayInputStream } from '../../../java/io/ByteArrayInputStream';
import type { InputStream } from '../../../java/io/InputStream';
import { InvalidMidiDataException } from './InvalidMidiDataException';
import type { MidiMessage } from './MidiMessage';
import type { Receiver } from './Receiver';
import { Sequence } from './Sequence';
import type { Sequencer } from './Sequencer';
import type { Transmitter } from './Transmitter';

class DefaultReceiver implements Receiver {
    send(_message: MidiMessage | null, _timeStamp: bigint): void {
    }

    close(): void {
    }
}

class DefaultTransmitter implements Transmitter {
    private receiver: Receiver | null = null;

    setReceiver(receiver: Receiver | null): void {
        this.receiver = receiver;
    }

    getReceiver(): Receiver | null {
        return this.receiver;
    }

    close(): void {
        this.receiver = null;
    }
}

class DefaultSequencer implements Sequencer {
    private readonly transmitter = new DefaultTransmitter();
    private sequence: Sequence | null = null;
    private loopCount = 0;
    private running = false;

    open(): void {
    }

    close(): void {
        this.running = false;
        this.sequence = null;
        this.transmitter.close();
    }

    getTransmitter(): Transmitter {
        return this.transmitter;
    }

    setSequence(sequence: Sequence | InputStream | null): void {
        if (sequence === null) {
            this.sequence = null;
        } else if (sequence instanceof Sequence) {
            this.sequence = sequence;
        } else {
            this.sequence = MidiSystem.getSequence(sequence);
        }
    }

    setLoopCount(count: number): void {
        this.loopCount = count | 0;
    }

    start(): void {
        if (this.sequence !== null) {
            this.running = true;
            void this.loopCount;
        }
    }

    stop(): void {
        this.running = false;
    }

    isRunning(): boolean {
        return this.running;
    }
}

// javax.sound.midi.MidiSystem
export class MidiSystem {
    // javax.sound.midi.MidiSystem.getReceiver()Ljavax/sound/midi/Receiver;
    static getReceiver(): Receiver {
        return new DefaultReceiver();
    }

    // javax.sound.midi.MidiSystem.getSequencer()Ljavax/sound/midi/Sequencer;
    // javax.sound.midi.MidiSystem.getSequencer(Z)Ljavax/sound/midi/Sequencer;
    static getSequencer(_connected = true): Sequencer {
        return new DefaultSequencer();
    }

    // javax.sound.midi.MidiSystem.getSequence(Ljava/io/InputStream;)Ljavax/sound/midi/Sequence;
    static getSequence(stream: InputStream | null): Sequence {
        if (stream === null) {
            throw new InvalidMidiDataException('Null MIDI stream');
        }
        if (stream instanceof ByteArrayInputStream) {
            return new Sequence(stream.readAllRemainingSync());
        }
        return new Sequence(new Uint8Array(0));
    }
}

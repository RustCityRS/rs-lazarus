// Copied by rs-lazarus from its std/src/javax/sound/midi/Sequencer.ts into the RuneScape 2 (rev
// 448) client (built 2007-02-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { InputStream } from '../../../java/io/InputStream';
import type { Sequence } from './Sequence';
import type { Transmitter } from './Transmitter';

// javax.sound.midi.Sequencer
export interface Sequencer {
    // javax.sound.midi.Sequencer.open()V
    open(): void;
    // javax.sound.midi.Sequencer.close()V
    close(): void;
    // javax.sound.midi.Sequencer.getTransmitter()Ljavax/sound/midi/Transmitter;
    getTransmitter(): Transmitter;
    // javax.sound.midi.Sequencer.setSequence(Ljavax/sound/midi/Sequence;)V
    // javax.sound.midi.Sequencer.setSequence(Ljava/io/InputStream;)V
    setSequence(sequence: Sequence | InputStream | null): void;
    // javax.sound.midi.Sequencer.setLoopCount(I)V
    setLoopCount(count: number): void;
    // javax.sound.midi.Sequencer.start()V
    start(): void;
    // javax.sound.midi.Sequencer.stop()V
    stop(): void;
    // javax.sound.midi.Sequencer.isRunning()Z
    isRunning(): boolean;
}

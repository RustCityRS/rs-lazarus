// Copied by rs-lazarus from its std/src/javax/sound/midi/Receiver.ts into the RuneScape 2 (rev 448)
// client (built 2007-02-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { MidiMessage } from './MidiMessage';

// javax.sound.midi.Receiver
export interface Receiver {
    // javax.sound.midi.Receiver.send(Ljavax/sound/midi/MidiMessage;J)V
    send(message: MidiMessage | null, timeStamp: bigint): void;
    // javax.sound.midi.Receiver.close()V
    close(): void;
}

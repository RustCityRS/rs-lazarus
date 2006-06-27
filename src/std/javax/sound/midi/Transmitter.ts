// Copied by rs-lazarus from its std/src/javax/sound/midi/Transmitter.ts into the RuneScape 2 (rev
// 417) client (built 2006-06-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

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

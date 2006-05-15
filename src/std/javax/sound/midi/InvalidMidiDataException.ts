// Copied by rs-lazarus from its std/src/javax/sound/midi/InvalidMidiDataException.ts into the
// RuneScape 2 (rev 402) client (built 2006-05-15), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../../../java/lang/Exception';

// javax.sound.midi.InvalidMidiDataException
export class InvalidMidiDataException extends Exception {
    // javax.sound.midi.InvalidMidiDataException.<init>()V
    // javax.sound.midi.InvalidMidiDataException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'InvalidMidiDataException';
    }
}

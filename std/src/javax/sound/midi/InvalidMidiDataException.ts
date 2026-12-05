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

import { AWTEvent } from '../AWTEvent';

// java.awt.event.ActionEvent
export class ActionEvent extends AWTEvent {
    // java.awt.event.ActionEvent.<init>(Ljava/lang/Object;ILjava/lang/String;)V
    constructor(source: unknown = null, id: number = 0, public readonly command: string | null = null) {
        super(source, id);
    }
}

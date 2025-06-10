// Copied by rs-lazarus from its std/src/java/awt/event/ActionEvent.ts into the Old School RuneScape
// (rev 231) client (built 2025-06-10), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { AWTEvent } from '../AWTEvent';

// java.awt.event.ActionEvent
export class ActionEvent extends AWTEvent {
    // java.awt.event.ActionEvent.actionCommand:Ljava/lang/String;
    public readonly command: string | null;

    // java.awt.event.ActionEvent.<init>(Ljava/lang/Object;ILjava/lang/String;)V
    constructor(source: unknown = null, id: number = 0, command: string | null = null) {
        super(source, id);
        this.command = command;
    }
}

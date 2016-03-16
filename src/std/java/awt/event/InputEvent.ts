// Copied by rs-lazarus from its std/src/java/awt/event/InputEvent.ts into the Old School RuneScape
// (rev 109) client (built 2016-03-16), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { AWTEvent } from '../AWTEvent';

// java.awt.event.InputEvent
export class InputEvent extends AWTEvent {
    private readonly when = Date.now();
    protected metaDown = false;
    // java.awt.event.InputEvent.modifiers:I
    protected modifiers = 0;

    // java.awt.event.InputEvent.getWhen()J
    getWhen(): bigint {
        return BigInt(this.when);
    }

    // java.awt.event.InputEvent.isAltDown()Z
    isAltDown(): boolean {
        return (this.modifiers & 8) !== 0;
    }

    // java.awt.event.InputEvent.isMetaDown()Z
    isMetaDown(): boolean {
        return this.metaDown;
    }

    // java.awt.event.InputEvent.getModifiers()I
    getModifiers(): number {
        return this.modifiers | 0;
    }
}

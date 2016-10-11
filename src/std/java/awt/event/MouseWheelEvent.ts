// Copied by rs-lazarus from its std/src/java/awt/event/MouseWheelEvent.ts into the Old School
// RuneScape (rev 123) client (built 2016-10-11), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { MouseEvent } from './MouseEvent';

// java.awt.event.MouseWheelEvent
export class MouseWheelEvent extends MouseEvent {
    // java.awt.event.MouseWheelEvent.wheelRotation:I
    public readonly wheelRotation: number;

    // Adapts browser wheel input to java.awt.event.MouseWheelEvent.
    constructor(x: number = 0, y: number = 0, wheelRotation: number = 0) {
        super(x, y);
        this.wheelRotation = wheelRotation;
    }

    // java.awt.event.MouseWheelEvent.getWheelRotation()I
    getWheelRotation(): number {
        return this.wheelRotation | 0;
    }
}

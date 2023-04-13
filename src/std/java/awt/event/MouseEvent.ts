// Copied by rs-lazarus from its std/src/java/awt/event/MouseEvent.ts into the Old School RuneScape
// (rev 213) client (built 2023-04-13), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InputEvent } from './InputEvent';

// java.awt.event.MouseEvent
export class MouseEvent extends InputEvent {
    // java.awt.event.MouseEvent.x:I
    public readonly x: number;
    // java.awt.event.MouseEvent.y:I
    public readonly y: number;

    /** Builds the AWT event from the page's changed button and legacy InputEvent modifiers. */
    // Adapts browser pointer input to java.awt.event.MouseEvent.
    constructor(x: number = 0, y: number = 0, private readonly button: number = 0, modifiers: number = 0) {
        super();
        this.x = x;
        this.y = y;
        this.metaDown = (modifiers & 4) !== 0;
        this.modifiers = modifiers;
    }

    // java.awt.event.MouseEvent.getX()I
    getX(): number {
        return this.x | 0;
    }

    // java.awt.event.MouseEvent.getY()I
    getY(): number {
        return this.y | 0;
    }

    // java.awt.event.MouseEvent.getButton()I
    getButton(): number {
        return this.button;
    }

    // java.awt.event.MouseEvent.getClickCount()I
    getClickCount(): number {
        return 1;
    }

    // java.awt.event.MouseEvent.isPopupTrigger()Z
    isPopupTrigger(): boolean {
        return this.metaDown;
    }

    // java.awt.event.InputEvent.consume()V
    consume(): void {
    }
}

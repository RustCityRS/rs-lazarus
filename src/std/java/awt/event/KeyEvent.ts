// Copied by rs-lazarus from its std/src/java/awt/event/KeyEvent.ts into the Old School RuneScape
// (rev 104) client (built 2016-01-05), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InputEvent } from './InputEvent';

// java.awt.event.KeyEvent
export class KeyEvent extends InputEvent {
    // java.awt.event.KeyEvent.keyCode:I
    public readonly keyCode: number;
    // java.awt.event.KeyEvent.keyChar:C
    public readonly keyChar: number;

    // Adapts browser key input to java.awt.event.KeyEvent.
    constructor(keyCode: number = 0, keyChar: number = 0, modifiers: number = 0) {
        super();
        this.keyCode = keyCode;
        this.keyChar = keyChar;
        this.modifiers = modifiers | 0;
    }

    // java.awt.event.KeyEvent.getKeyCode()I
    getKeyCode(): number {
        return this.keyCode | 0;
    }

    // java.awt.event.KeyEvent.getKeyChar()C
    getKeyChar(): number {
        return this.keyChar & 0xffff;
    }

    // java.awt.event.InputEvent.consume()V
    consume(): void {
    }
}

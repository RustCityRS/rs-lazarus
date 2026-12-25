import { InputEvent } from './InputEvent';

// java.awt.event.KeyEvent
export class KeyEvent extends InputEvent {
    // Adapts browser key input to java.awt.event.KeyEvent.
    constructor(public readonly keyCode: number = 0, public readonly keyChar: number = 0, modifiers: number = 0) {
        super();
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
    consume(): void {}
}

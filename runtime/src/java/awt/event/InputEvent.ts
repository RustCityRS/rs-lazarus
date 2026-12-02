import { AWTEvent } from '../AWTEvent';

// java.awt.event.InputEvent
export class InputEvent extends AWTEvent {
    protected metaDown = false;
    // java.awt.event.InputEvent.modifiers:I
    protected modifiers = 0;

    // java.awt.event.InputEvent.isMetaDown()Z
    isMetaDown(): boolean {
        return this.metaDown;
    }

    // java.awt.event.InputEvent.getModifiers()I
    getModifiers(): number {
        return this.modifiers | 0;
    }
}

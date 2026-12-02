import { InputEvent } from './InputEvent';

// java.awt.event.MouseEvent
export class MouseEvent extends InputEvent {
    // java.awt.event.MouseEvent.x:I
    public readonly x: number;
    // java.awt.event.MouseEvent.y:I
    public readonly y: number;

    constructor(x: number = 0, y: number = 0, metaDown: boolean = false) {
        super();
        this.x = x;
        this.y = y;
        this.metaDown = metaDown;
        this.modifiers = metaDown ? 4 : 16;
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
        // BUTTON3 for the secondary (meta) button, BUTTON1 otherwise.
        return this.metaDown ? 3 : 1;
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
    consume(): void {}
}

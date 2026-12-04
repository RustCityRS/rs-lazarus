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

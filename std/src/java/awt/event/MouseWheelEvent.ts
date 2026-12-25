import { MouseEvent } from './MouseEvent';

// java.awt.event.MouseWheelEvent
export class MouseWheelEvent extends MouseEvent {
    // Adapts browser wheel input to java.awt.event.MouseWheelEvent.
    constructor(x: number = 0, y: number = 0, public readonly wheelRotation: number = 0) {
        super(x, y);
    }

    // java.awt.event.MouseWheelEvent.getWheelRotation()I
    getWheelRotation(): number {
        return this.wheelRotation | 0;
    }
}

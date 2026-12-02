import type { MouseWheelEvent } from './MouseWheelEvent';

// java.awt.event.MouseWheelListener
export interface MouseWheelListener {
    // java.awt.event.MouseWheelListener.mouseWheelMoved(Ljava/awt/event/MouseWheelEvent;)V
    mouseWheelMoved(e: MouseWheelEvent | null): void;
}

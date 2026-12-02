import type { MouseEvent } from './MouseEvent';

// java.awt.event.MouseMotionListener
export interface MouseMotionListener {
    // java.awt.event.MouseMotionListener.mouseDragged(Ljava/awt/event/MouseEvent;)V
    mouseDragged(e: MouseEvent | null): void;
    // java.awt.event.MouseMotionListener.mouseMoved(Ljava/awt/event/MouseEvent;)V
    mouseMoved(e: MouseEvent | null): void;
}

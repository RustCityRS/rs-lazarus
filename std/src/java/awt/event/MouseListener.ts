import type { MouseEvent } from './MouseEvent';

// java.awt.event.MouseListener
export interface MouseListener {
    // java.awt.event.MouseListener.mouseClicked(Ljava/awt/event/MouseEvent;)V
    mouseClicked(e: MouseEvent | null): void;
    // java.awt.event.MouseListener.mouseEntered(Ljava/awt/event/MouseEvent;)V
    mouseEntered(e: MouseEvent | null): void;
    // java.awt.event.MouseListener.mouseExited(Ljava/awt/event/MouseEvent;)V
    mouseExited(e: MouseEvent | null): void;
    // java.awt.event.MouseListener.mousePressed(Ljava/awt/event/MouseEvent;)V
    mousePressed(e: MouseEvent | null): void;
    // java.awt.event.MouseListener.mouseReleased(Ljava/awt/event/MouseEvent;)V
    mouseReleased(e: MouseEvent | null): void;
}

import type { KeyEvent } from './KeyEvent';

// java.awt.event.KeyListener
export interface KeyListener {
    // java.awt.event.KeyListener.keyPressed(Ljava/awt/event/KeyEvent;)V
    keyPressed(e: KeyEvent | null): void;
    // java.awt.event.KeyListener.keyReleased(Ljava/awt/event/KeyEvent;)V
    keyReleased(e: KeyEvent | null): void;
    // java.awt.event.KeyListener.keyTyped(Ljava/awt/event/KeyEvent;)V
    keyTyped(e: KeyEvent | null): void;
}

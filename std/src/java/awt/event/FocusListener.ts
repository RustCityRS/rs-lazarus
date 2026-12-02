import type { FocusEvent } from './FocusEvent';

// java.awt.event.FocusListener
export interface FocusListener {
    // java.awt.event.FocusListener.focusGained(Ljava/awt/event/FocusEvent;)V
    focusGained(e: FocusEvent | null): void;
    // java.awt.event.FocusListener.focusLost(Ljava/awt/event/FocusEvent;)V
    focusLost(e: FocusEvent | null): void;
}

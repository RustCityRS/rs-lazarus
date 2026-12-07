import type { MouseEvent } from '../../java/awt/event/MouseEvent';

// javax.swing.SwingUtilities
export class SwingUtilities {
    // InputEvent.BUTTON1_MASK, BUTTON2_MASK, BUTTON3_MASK (the legacy modifiers AWT still sets).
    private static readonly BUTTON1_MASK = 16;
    private static readonly BUTTON2_MASK = 8;
    private static readonly BUTTON3_MASK = 4;

    // javax.swing.SwingUtilities.isLeftMouseButton(Ljava/awt/event/MouseEvent;)Z
    static isLeftMouseButton(event: MouseEvent | null): boolean {
        return event !== null && (event.getButton() === 1 || (event.getModifiers() & SwingUtilities.BUTTON1_MASK) !== 0);
    }

    // javax.swing.SwingUtilities.isMiddleMouseButton(Ljava/awt/event/MouseEvent;)Z
    static isMiddleMouseButton(event: MouseEvent | null): boolean {
        return event !== null && (event.getButton() === 2 || (event.getModifiers() & SwingUtilities.BUTTON2_MASK) !== 0);
    }

    // javax.swing.SwingUtilities.isRightMouseButton(Ljava/awt/event/MouseEvent;)Z
    static isRightMouseButton(event: MouseEvent | null): boolean {
        return event !== null && (event.getButton() === 3 || (event.getModifiers() & SwingUtilities.BUTTON3_MASK) !== 0);
    }
}

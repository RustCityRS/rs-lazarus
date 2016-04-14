// Copied by rs-lazarus from its std/src/java/awt/event/MouseListener.ts into the Old School
// RuneScape (rev 112) client (built 2016-04-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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

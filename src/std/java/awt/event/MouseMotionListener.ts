// Copied by rs-lazarus from its std/src/java/awt/event/MouseMotionListener.ts into the Old School
// RuneScape (rev 173) client (built 2018-08-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { MouseEvent } from './MouseEvent';

// java.awt.event.MouseMotionListener
export interface MouseMotionListener {
    // java.awt.event.MouseMotionListener.mouseDragged(Ljava/awt/event/MouseEvent;)V
    mouseDragged(e: MouseEvent | null): void;
    // java.awt.event.MouseMotionListener.mouseMoved(Ljava/awt/event/MouseEvent;)V
    mouseMoved(e: MouseEvent | null): void;
}

// Copied by rs-lazarus from its std/src/java/awt/event/MouseWheelListener.ts into the Old School
// RuneScape (rev 144) client (built 2017-06-06), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { MouseWheelEvent } from './MouseWheelEvent';

// java.awt.event.MouseWheelListener
export interface MouseWheelListener {
    // java.awt.event.MouseWheelListener.mouseWheelMoved(Ljava/awt/event/MouseWheelEvent;)V
    mouseWheelMoved(e: MouseWheelEvent | null): void;
}

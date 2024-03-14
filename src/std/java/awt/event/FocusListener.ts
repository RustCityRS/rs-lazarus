// Copied by rs-lazarus from its std/src/java/awt/event/FocusListener.ts into the Old School
// RuneScape (rev 221) client (built 2024-03-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { FocusEvent } from './FocusEvent';

// java.awt.event.FocusListener
export interface FocusListener {
    // java.awt.event.FocusListener.focusGained(Ljava/awt/event/FocusEvent;)V
    focusGained(e: FocusEvent | null): void;
    // java.awt.event.FocusListener.focusLost(Ljava/awt/event/FocusEvent;)V
    focusLost(e: FocusEvent | null): void;
}

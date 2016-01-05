// Copied by rs-lazarus from its std/src/java/awt/event/KeyListener.ts into the Old School RuneScape
// (rev 104) client (built 2016-01-05), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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

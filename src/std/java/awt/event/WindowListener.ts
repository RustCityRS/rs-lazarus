// Copied by rs-lazarus from its std/src/java/awt/event/WindowListener.ts into the Old School
// RuneScape (rev 130) client (built 2017-01-11), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { WindowEvent } from './WindowEvent';

// java.awt.event.WindowListener
export interface WindowListener {
    // java.awt.event.WindowListener.windowActivated(Ljava/awt/event/WindowEvent;)V
    windowActivated(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowClosed(Ljava/awt/event/WindowEvent;)V
    windowClosed(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowClosing(Ljava/awt/event/WindowEvent;)V
    windowClosing(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowDeactivated(Ljava/awt/event/WindowEvent;)V
    windowDeactivated(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowDeiconified(Ljava/awt/event/WindowEvent;)V
    windowDeiconified(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowIconified(Ljava/awt/event/WindowEvent;)V
    windowIconified(e: WindowEvent | null): void;
    // java.awt.event.WindowListener.windowOpened(Ljava/awt/event/WindowEvent;)V
    windowOpened(e: WindowEvent | null): void;
}

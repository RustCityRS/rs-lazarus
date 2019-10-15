// Copied by rs-lazarus from its std/src/java/awt/Window.ts into the Old School RuneScape (rev 185)
// client (built 2019-10-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Container } from './Container';
import type { WindowListener } from './event/WindowListener';

// java.awt.Window
export class Window extends Container {
    // java.awt.Window.addWindowListener(Ljava/awt/event/WindowListener;)V
    addWindowListener(_l: WindowListener | null): void {
    }
    // java.awt.Window.show()V
    show(): void {
    }
    // java.awt.Window.toFront()V
    toFront(): void {
    }
    // java.awt.Window.pack()V
    pack(): void {
    }
    // java.awt.Component.setVisible(Z)V
    override setVisible(visible: boolean): void {
        // Do not toggle $canvas.hidden: the shared host canvas stays visible when a fullscreen
        // Frame closes and its child Canvas moves back to the Applet.
        this.showing = visible;
    }
    // java.awt.Window.dispose()V
    dispose(): void {
        this.showing = false;
        this.$canvas = null;
    }
}

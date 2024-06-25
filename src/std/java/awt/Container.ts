// Copied by rs-lazarus from its std/src/java/awt/Container.ts into the Old School RuneScape (rev
// 223) client (built 2024-06-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Component } from './Component';
import type { Graphics } from './Graphics';
import { Graphics2D } from './Graphics2D';
import { Insets } from './Insets';

// java.awt.Container
export class Container extends Component {
    private readonly children: Component[] = [];
    // java.awt.Container.setFocusCycleRoot(Z)V
    setFocusCycleRoot(_enabled: boolean): void {
    }

    // java.awt.Container.setLayout(Ljava/awt/LayoutManager;)V
    setLayout(_mgr: unknown): void {
    }

    // java.awt.Component.getGraphics()Ljava/awt/Graphics;
    override getGraphics(): Graphics | null {
        // When a child heavyweight Canvas owns the backing canvas, container-level margin fills
        // must not overwrite the child's drawing surface.
        if (this.children.length > 0) {
            return new Graphics2D(null);
        }
        return super.getGraphics();
    }

    /** Associates the shared host canvas with this container without duplicating input listeners. */
    $bindHostCanvas(canvas: HTMLCanvasElement | null): void {
        this.$canvas = canvas;
    }

    // Forwards focus loss from a java.awt.Container to its child components.
    $notifyChildrenFocusLost(): void {
        for (const child of this.children) {
            child.$dispatchFocusLost();
        }
    }

    // java.awt.Container.add(Ljava/awt/Component;)Ljava/awt/Component;
    add(comp: Component | null): Component | null {
        if (comp === null) {
            return null;
        }
        if (!this.children.includes(comp)) {
            this.children.push(comp);
        }
        comp.parent = this;
        if (this.$canvas !== null) {
            comp.attachCanvas(this.$canvas);
        }
        return comp;
    }

    // java.awt.Container.remove(Ljava/awt/Component;)V
    remove(comp: Component | null): void {
        if (comp === null) {
            return;
        }
        const idx = this.children.indexOf(comp);
        if (idx !== -1) {
            this.children.splice(idx, 1);
        }
        if (comp.parent === this) {
            comp.parent = null;
        }
        comp.detachCanvas(this);
    }

    // java.awt.Container.getInsets()Ljava/awt/Insets;
    getInsets(): Insets {
        return new Insets(0, 0, 0, 0);
    }
}

import type { Component } from './Component';
import type { Container } from './Container';
import type { Dimension } from './Dimension';

// java.awt.LayoutManager
export interface LayoutManager {
    // java.awt.LayoutManager.addLayoutComponent(Ljava/lang/String;Ljava/awt/Component;)V
    addLayoutComponent(name: string | null, comp: Component | null): void;
    // java.awt.LayoutManager.removeLayoutComponent(Ljava/awt/Component;)V
    removeLayoutComponent(comp: Component | null): void;
    // java.awt.LayoutManager.preferredLayoutSize(Ljava/awt/Container;)Ljava/awt/Dimension;
    preferredLayoutSize(parent: Container | null): Dimension | null;
    // java.awt.LayoutManager.minimumLayoutSize(Ljava/awt/Container;)Ljava/awt/Dimension;
    minimumLayoutSize(parent: Container | null): Dimension | null;
    // java.awt.LayoutManager.layoutContainer(Ljava/awt/Container;)V
    layoutContainer(parent: Container | null): void;
}

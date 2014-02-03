// Copied by rs-lazarus from its std/src/javax/swing/JFileChooser.ts into the RuneScape 3 (rev 794)
// client (built 2014-02-03), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Component } from '../../java/awt/Component';
import { File } from '../../java/io/File';
import type { FileFilter } from './filechooser/FileFilter';

// javax.swing.JFileChooser
export class JFileChooser {
    private selected: File | null = null;
    private title = '';
    private filter: FileFilter | null = null;
    private mode = 0;
    private acceptAll = true;

    // javax.swing.JFileChooser.<init>(Ljava/lang/String;)V
    constructor(private readonly directory: string | null) {
    }

    // javax.swing.JFileChooser.setAcceptAllFileFilterUsed(Z)V
    setAcceptAllFileFilterUsed(allowed: boolean): void {
        this.acceptAll = allowed;
    }

    // javax.swing.JFileChooser.setDialogTitle(Ljava/lang/String;)V
    setDialogTitle(title: string | null): void {
        this.title = title ?? '';
    }

    // javax.swing.JFileChooser.setFileFilter(Ljavax/swing/filechooser/FileFilter;)V
    setFileFilter(filter: FileFilter | null): void {
        this.filter = filter;
    }

    // javax.swing.JFileChooser.setFileSelectionMode(I)V
    setFileSelectionMode(mode: number): void {
        this.mode = mode;
    }

    // javax.swing.JFileChooser.getSelectedFile()Ljava/io/File;
    getSelectedFile(): File | null {
        return this.selected;
    }

    // javax.swing.JFileChooser.showOpenDialog(Ljava/awt/Component;)I
    // (Async because the filter's `accept` may be.)
    async showOpenDialog(_parent: Component | null): Promise<number> {
        const path = typeof window === 'undefined' ? null : window.prompt(this.title, this.directory ?? '');
        if (!path) {
            return 1;
        }
        const file = new File(path);
        if (!file.exists() || (this.mode === 1 && !file.isDirectory()) || (this.mode === 0 && file.isDirectory())) {
            return 1;
        }
        if (!this.acceptAll && this.filter && !(await this.filter.accept(file))) {
            return 1;
        }
        this.selected = file;
        return 0;
    }
}

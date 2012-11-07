// Copied by rs-lazarus from its std/src/javax/swing/filechooser/FileFilter.ts into the RuneScape
// 742 client (built 2012-11-07), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { File } from '../../../java/io/File';

// javax.swing.filechooser.FileFilter
export abstract class FileFilter {
    // javax.swing.filechooser.FileFilter.accept(Ljava/io/File;)Z
    abstract accept(file: File | null): boolean;
    // javax.swing.filechooser.FileFilter.getDescription()Ljava/lang/String;
    abstract getDescription(): string | null;
}

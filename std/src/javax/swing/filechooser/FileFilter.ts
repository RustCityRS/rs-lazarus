import type { File } from '../../../java/io/File';

// javax.swing.filechooser.FileFilter
export abstract class FileFilter {
    // javax.swing.filechooser.FileFilter.accept(Ljava/io/File;)Z
    // (A client's filter may wait: its `accept` can call code that suspends.)
    abstract accept(file: File | null): boolean | Promise<boolean>;
    // javax.swing.filechooser.FileFilter.getDescription()Ljava/lang/String;
    abstract getDescription(): string | null;
}

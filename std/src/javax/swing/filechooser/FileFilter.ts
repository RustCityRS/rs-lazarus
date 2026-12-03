import type { File } from '../../../java/io/File';

// javax.swing.filechooser.FileFilter
export abstract class FileFilter {
    // javax.swing.filechooser.FileFilter.accept(Ljava/io/File;)Z
    abstract accept(file: File | null): boolean;
    // javax.swing.filechooser.FileFilter.getDescription()Ljava/lang/String;
    abstract getDescription(): string | null;
}

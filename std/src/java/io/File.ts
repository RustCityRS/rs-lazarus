import {
    deleteVirtualFile,
    ephemeralFiles,
    fileMeta,
    normalizePath,
    recordParentDirs,
    virtualDirs,
} from '../../web/virtual-fs';
import { opfsActive, opfsDelete } from '../../web/opfs-fs';

// java.io.File
export class File {
    // java.io.File.path:Ljava/lang/String;
    readonly path: string;

    // java.io.File.<init>(Ljava/lang/String;)V
    // java.io.File.<init>(Ljava/io/File;Ljava/lang/String;)V
    // java.io.File.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(parentOrPath: File | string | null, child?: string | null) {
        if (parentOrPath instanceof File) {
            const base = parentOrPath.path.replace(/\/+$/, '');
            this.path = normalizePath(child ? `${base}/${child}` : base);
        } else if (child !== undefined && child !== null) {
            const base = (parentOrPath ?? '').replace(/\/+$/, '');
            this.path = normalizePath(base ? `${base}/${child}` : child);
        } else {
            this.path = normalizePath(parentOrPath ?? '');
        }
    }

    // java.io.File.exists()Z
    exists(): boolean {
        const key = this.path.replace(/\/+$/, '');
        return (
            fileMeta.has(this.path) ||
            fileMeta.has(key) ||
            ephemeralFiles.has(this.path) ||
            ephemeralFiles.has(key) ||
            virtualDirs.has(key)
        );
    }

    // java.io.File.length()J
    length(): bigint {
        const eph = ephemeralFiles.get(this.path);
        if (eph !== undefined) return BigInt(eph.length);
        return BigInt(fileMeta.get(this.path)?.size ?? 0);
    }

    // java.io.File.mkdir()Z
    mkdir(): boolean {
        const key = this.path.replace(/\/+$/, '');
        if (key.length > 0) virtualDirs.add(key);
        return true;
    }

    // java.io.File.mkdirs()Z
    mkdirs(): boolean {
        const key = this.path.replace(/\/+$/, '');
        if (key.length > 0) {
            virtualDirs.add(key);
            recordParentDirs(key);
        }
        return true;
    }

    // java.io.File.delete()Z
    delete(): boolean {
        return opfsActive() ? opfsDelete(this.path) : deleteVirtualFile(this.path);
    }

    // java.io.File.getPath()Ljava/lang/String;
    getPath(): string {
        return this.path;
    }

    // java.io.File.getAbsolutePath()Ljava/lang/String;
    getAbsolutePath(): string {
        return this.path;
    }

    // java.io.File.getCanonicalPath()Ljava/lang/String;
    getCanonicalPath(): string {
        return this.path;
    }

    // java.io.File.getName()Ljava/lang/String;
    getName(): string {
        const idx = this.path.lastIndexOf('/');
        return idx < 0 ? this.path : this.path.substring(idx + 1);
    }
}

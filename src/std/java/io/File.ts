// Copied by rs-lazarus from its std/src/java/io/File.ts into the Old School RuneScape (rev 127)
// client (built 2016-11-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import {
    deleteVirtualFile,
    ephemeralFiles,
    fileMeta,
    normalizePath,
    recordParentDirs,
    readVirtualFile,
    writeVirtualFile,
    virtualDirs,
} from '../../web/virtual-fs';
import { opfsActive, opfsDelete, opfsReadWhole, opfsWriteWhole } from '../../web/opfs-fs';

// java.io.File
export class File {
    // java.io.File.separatorChar:C
    static readonly separatorChar = 47;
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

    // java.io.File.getParent()Ljava/lang/String;
    getParent(): string | null {
        const key = this.path.replace(/\/+$/, '');
        const last = key.lastIndexOf('/');
        return last < 0 ? null : key.slice(0, last) || '/';
    }

    // java.io.File.isDirectory()Z
    isDirectory(): boolean {
        return this.path === '/' || virtualDirs.has(this.path.replace(/\/+$/, ''));
    }

    // java.io.File.isFile()Z
    isFile(): boolean {
        const path = this.path.replace(/\/+$/, '');
        return fileMeta.has(path) || ephemeralFiles.has(path);
    }

    // java.io.File.canRead()Z
    canRead(): boolean {
        return this.isDirectory() || this.isFile();
    }

    // java.io.File.listFiles()[Ljava/io/File;
    listFiles(): File[] | null {
        if (!this.isDirectory()) {
            return null;
        }
        const prefix = this.path.replace(/\/+$/, '') + '/';
        const children = new Set<string>();
        for (const paths of [fileMeta.keys(), ephemeralFiles.keys(), virtualDirs.keys()]) {
            for (const path of paths) {
                if (path.startsWith(prefix)) {
                    const child = path.slice(prefix.length).split('/')[0];
                    if (child) {
                        children.add(child);
                    }
                }
            }
        }
        return [...children].map(name => new File(this, name));
    }

    // java.io.File.renameTo(Ljava/io/File;)Z
    renameTo(dest: File | null): boolean {
        if (!dest) {
            throw new TypeError('NullPointerException');
        }
        if (this.path === dest.path) {
            return this.exists();
        }
        if (dest.exists() || this.isDirectory()) {
            return false;
        }
        const opfs = opfsActive();
        const data = opfs ? opfsReadWhole(this.path) : readVirtualFile(this.path);
        if (!data) {
            return false;
        }
        if (opfs) {
            if (!opfsWriteWhole(dest.path, data)) {
                return false;
            }
        } else {
            writeVirtualFile(dest.path, data);
        }
        if (this.delete()) {
            return true;
        }
        dest.delete();
        return false;
    }

    // java.io.File.toString()Ljava/lang/String;
    toString(): string {
        return this.path;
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
        if (eph !== undefined) {
            return BigInt(eph.length);
        }
        return BigInt(fileMeta.get(this.path)?.size ?? 0);
    }

    // java.io.File.mkdir()Z
    mkdir(): boolean {
        const key = this.path.replace(/\/+$/, '');
        if (key.length > 0) {
            virtualDirs.add(key);
        }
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

// Copied by rs-lazarus from its std/src/java/io/FileOutputStream.ts into the RuneScape 2 Beta (rev
// 204) client (built 2004-03-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { isEphemeralAudioScratch, normalizePath, writeVirtualFile } from '../../web/virtual-fs';
import { opfsActive, opfsWriteWhole } from '../../web/opfs-fs';
import { File } from './File';
import { OutputStream } from './OutputStream';

// java.io.FileOutputStream
export class FileOutputStream extends OutputStream {
    readonly path: string | null;
    private chunks: Uint8Array[] = [];

    // java.io.FileOutputStream.<init>(Ljava/io/File;)V
    // java.io.FileOutputStream.<init>(Ljava/lang/String;)V
    constructor(fileOrPath: File | string | null) {
        super();
        const p = fileOrPath instanceof File ? fileOrPath.path : fileOrPath;
        this.path = p !== null ? normalizePath(p) : null;
    }

    // java.io.FileOutputStream.write(I)V
    // java.io.FileOutputStream.write([BII)V
    override write(b: Int8Array | number | null, off = 0, len?: number): void {
        if (typeof b === 'number') {
            this.chunks.push(new Uint8Array([b & 0xff]));
        } else if (b instanceof Int8Array) {
            const start = off | 0;
            const count = (len ?? b.length - start) | 0;
            const copy = new Uint8Array(count);
            for (let i = 0; i < count; i++) {
                copy[i] = b[start + i] & 0xff;
            }
            this.chunks.push(copy);
        }
    }

    // java.io.FileOutputStream.close()V
    override close(): void {
        if (this.path === null) {
            return;
        }
        let total = 0;
        for (const c of this.chunks) {
            total += c.length;
        }
        const merged = new Int8Array(total);
        let pos = 0;
        for (const c of this.chunks) {
            for (let i = 0; i < c.length; i++) {
                merged[pos++] = c[i];
            }
        }
        if (opfsActive() && !isEphemeralAudioScratch(this.path)) {
            opfsWriteWhole(this.path, merged);
        } else {
            writeVirtualFile(this.path, merged);
        }
    }
}

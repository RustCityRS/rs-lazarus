// Copied by rs-lazarus from its std/src/java/io/FileInputStream.ts into the Old School RuneScape
// (rev 229) client (built 2025-02-11), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { ephemeralFiles, fileMeta, normalizePath, readRange } from '../../web/virtual-fs';
import { opfsActive, opfsOpen, opfsRead } from '../../web/opfs-fs';
import { File } from './File';
import { FileChannel } from '../nio/channels/FileChannel';
import { InputStream } from './InputStream';
import { IOException } from './IOException';

// java.io.FileInputStream
export class FileInputStream extends InputStream {
    readonly path: string;
    private channel?: FileChannel;
    private pos = 0;
    private readonly singleByte = new Int8Array(1);

    // java.io.FileInputStream.<init>(Ljava/io/File;)V
    // java.io.FileInputStream.<init>(Ljava/lang/String;)V
    constructor(fileOrPath: File | string | null) {
        super();
        const p = fileOrPath instanceof File ? fileOrPath.path : fileOrPath;
        const norm = p !== null ? normalizePath(p) : null;
        if (norm === null || (!fileMeta.has(norm) && !ephemeralFiles.has(norm))) {
            throw new IOException('FileNotFoundException: ' + (p ?? 'null'));
        }
        this.path = norm;
    }

    // java.io.FileInputStream.read()I
    override read(): Promise<number>;
    // java.io.FileInputStream.read([BII)I
    override read(b: Int8Array | null, off: number, len: number): Promise<number>;
    // Implements the java.io.FileInputStream.read overloads above.
    override async read(b?: Int8Array | null, off = 0, len = 0): Promise<number> {
        if (opfsActive() && !ephemeralFiles.has(this.path)) {
            return this.readNow(b, off, len);
        }
        if (b === undefined) {
            const n = await readRange(this.path, this.pos, this.singleByte, 0, 1);
            if (n <= 0) {
                return -1;
            }
            this.pos++;
            return this.singleByte[0] & 0xff;
        }
        if (b === null) {
            throw new TypeError('NullPointerException');
        }
        const reqLen = len | 0;
        if (reqLen <= 0) {
            return 0;
        }
        const n = await readRange(this.path, this.pos, b, off | 0, reqLen);
        if (n > 0) {
            this.pos += n;
        }
        return n;
    }

    /** a read from OPFS, which needs no waiting */
    private readNow(b: Int8Array | null | undefined, off: number, len: number): number {
        const file = opfsOpen(this.path, false);
        if (file === null) {
            throw new IOException('FileNotFoundException: ' + this.path);
        }
        if (b === undefined) {
            const n = opfsRead(file, this.pos, this.singleByte, 0, 1);
            if (n <= 0) {
                return -1;
            }
            this.pos++;
            return this.singleByte[0] & 0xff;
        }
        if (b === null) {
            throw new TypeError('NullPointerException');
        }
        const reqLen = len | 0;
        if (reqLen <= 0) {
            return 0;
        }
        const n = opfsRead(file, this.pos, b, off | 0, reqLen);
        if (n > 0) {
            this.pos += n;
        }
        return n;
    }

    // java.io.FileInputStream.getChannel()Ljava/nio/channels/FileChannel;
    getChannel(): FileChannel {
        return this.channel ??= new FileChannel(() => BigInt(this.available() + this.pos));
    }

    // java.io.FileInputStream.available()I
    override available(): number {
        const size = ephemeralFiles.get(this.path)?.length ?? fileMeta.get(this.path)?.size ?? 0;
        return Math.max(0, size - this.pos);
    }
}

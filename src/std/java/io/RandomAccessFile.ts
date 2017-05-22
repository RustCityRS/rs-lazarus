// Copied by rs-lazarus from its std/src/java/io/RandomAccessFile.ts into the Old School RuneScape
// (rev 141) client (built 2017-05-22), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import {
    VIRTUAL_FS_PAGE_SIZE,
    dirtyMetas,
    dirtyPages,
    ensurePaged,
    ensurePagedSync,
    fileMeta,
    flushDirtySync,
    lru,
    lruGet,
    lruPut,
    normalizePath,
    pageCacheKey,
    pageStorageKey,
    persistMeta,
    readPage,
    readRangeSync,
    scheduleDirtyFlush,
} from '../../web/virtual-fs';
import { opfsActive, opfsClose, opfsFlush, opfsOpen, opfsRead, opfsSetLength, opfsWrite, type OpfsFile } from '../../web/opfs-fs';
import { FileDescriptor } from './FileDescriptor';
import { SyncFailedException } from './SyncFailedException';
import { File } from './File';
import { IOException } from './IOException';

// java.io.RandomAccessFile
// Reads are synchronous, as in Java. The file is in OPFS, read and written synchronously (see
// `opfs-fs.ts`): by the disk worker, through shared memory, for a client on the page's main thread
// (or by the client's own worker). Without one it is page-backed over IndexedDB with every page held
// in memory (`loadAllPages`); a read of a range not in memory (still being written, or with a
// smaller page cache) throws an IOException while its pages load, which a client's disk cache
// takes as "not cached".
export class RandomAccessFile {
    private readonly path: string;
    private descriptor?: FileDescriptor;
    private closed = false;
    private pos = 0;
    /** the OPFS file, when files are kept there */
    private readonly opfs: OpfsFile | null = null;
    private readonly singleByte = new Int8Array(1);
    private writeQueue: Promise<void> = Promise.resolve();
    private pendingAsyncWrites = 0;

    // java.io.RandomAccessFile.<init>(Ljava/io/File;Ljava/lang/String;)V
    // java.io.RandomAccessFile.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(fileOrPath: File | string | null, mode?: string | null) {
        const p = fileOrPath instanceof File ? fileOrPath.path : fileOrPath;
        if (p === null) {
            throw new TypeError('NullPointerException');
        }
        this.path = normalizePath(p);
        if (opfsActive()) {
            this.opfs = opfsOpen(this.path, Boolean(mode && mode.includes('w')));
            if (this.opfs === null) {
                throw new IOException('FileNotFoundException: ' + this.path);
            }
            return;
        }
        if (!fileMeta.has(this.path)) {
            if (mode && mode.includes('w')) {
                persistMeta(this.path, { size: 0, paged: true, pageCount: 0 });
            } else {
                throw new IOException('FileNotFoundException: ' + this.path);
            }
        }
    }

    // java.io.RandomAccessFile.seek(J)V
    seek(pos: bigint): void {
        this.pos = Number(pos);
    }

    // java.io.RandomAccessFile.length()J
    length(): bigint {
        if (this.opfs !== null) {
            return BigInt(this.opfs.size);
        }
        return BigInt(fileMeta.get(this.path)?.size ?? 0);
    }

    // java.io.RandomAccessFile.setLength(J)V
    setLength(size: bigint): void {
        if (this.opfs !== null) {
            opfsSetLength(this.path, this.opfs, Number(size));
            if (this.pos > Number(size)) {
                this.pos = Number(size);
            }
        }
    }

    // java.io.RandomAccessFile.read()I
    read(): number;
    // java.io.RandomAccessFile.read([BII)I
    read(b: Int8Array | null, off: number, len: number): number;
    // Implements the java.io.RandomAccessFile.read overloads above.
    read(b?: Int8Array | null, off = 0, len = 0): number {
        if (b === undefined) {
            const n = this.readAt(this.singleByte, 0, 1);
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
        const n = this.readAt(b, off | 0, reqLen);
        if (n > 0) {
            this.pos += n;
        }
        return n;
    }

    // Reads from the file storage backing java.io.RandomAccessFile at the current position.
    private readAt(out: Int8Array, off: number, len: number): number {
        if (this.opfs !== null) {
            return opfsRead(this.opfs, this.pos, out, off, len);
        }
        const n = this.pendingAsyncWrites > 0 ? null : readRangeSync(this.path, this.pos, out, off, len);
        if (n === null) {
            throw new IOException(`${this.path}: bytes ${this.pos}..${this.pos + len} are not in memory yet`);
        }
        return n;
    }

    // java.io.RandomAccessFile.readFully([B)V
    // java.io.RandomAccessFile.readFully([BII)V
    readFully(b: Int8Array | null, off = 0, len?: number): void {
        if (b === null) {
            throw new TypeError('NullPointerException');
        }
        const target = len ?? b.length - off;
        let readTotal = 0;
        while (readTotal < target) {
            const n = this.read(b, off + readTotal, target - readTotal);
            if (n < 0) {
                throw new IOException('EOF');
            }
            readTotal += n;
        }
    }

    // java.io.RandomAccessFile.write(I)V
    // java.io.RandomAccessFile.write([BII)V
    write(b: Int8Array | number | null, off = 0, len?: number): void {
        if (this.opfs !== null) {
            if (typeof b === 'number') {
                this.singleByte[0] = b;
                opfsWrite(this.path, this.opfs, this.pos, this.singleByte, 0, 1);
                this.pos++;
            } else if (b instanceof Int8Array) {
                const start = off | 0;
                const count = (len ?? b.length - start) | 0;
                if (count <= 0) {
                    return;
                }
                opfsWrite(this.path, this.opfs, this.pos, b, start, count);
                this.pos += count;
            }
            return;
        }
        let payload: Uint8Array;
        if (typeof b === 'number') {
            payload = new Uint8Array([b & 0xff]);
        } else if (b instanceof Int8Array) {
            const start = off | 0;
            const count = (len ?? b.length - start) | 0;
            if (count <= 0) {
                return;
            }
            payload = new Uint8Array(count);
            for (let i = 0; i < count; i++) {
                payload[i] = b[start + i] & 0xff;
            }
        } else {
            return;
        }

        const writePos = this.pos;
        this.pos += payload.byteLength;

        let existing = fileMeta.get(this.path);
        if (existing !== undefined && !existing.paged && this.pendingAsyncWrites === 0) {
            // a small whole file in memory becomes pages now, so the write need not wait
            existing = ensurePagedSync(this.path) ?? existing;
        }
        const startPage = Math.floor(writePos / VIRTUAL_FS_PAGE_SIZE);
        const endPage = Math.floor((writePos + payload.byteLength - 1) / VIRTUAL_FS_PAGE_SIZE);
        if (this.pendingAsyncWrites === 0 && existing?.paged) {
            let allResident = true;
            for (let p = startPage; p <= endPage; p++) {
                if (p < existing.pageCount && !lru.has(pageCacheKey(this.path, p))) {
                    allResident = false;
                    break;
                }
            }
            if (allResident) {
                let remaining = payload.byteLength;
                let curPos = writePos;
                let srcOff = 0;
                while (remaining > 0) {
                    const pageIndex = Math.floor(curPos / VIRTUAL_FS_PAGE_SIZE);
                    const pageOffset = curPos - pageIndex * VIRTUAL_FS_PAGE_SIZE;
                    const take = Math.min(remaining, VIRTUAL_FS_PAGE_SIZE - pageOffset);
                    const cKey = pageCacheKey(this.path, pageIndex);
                    let page = lruGet(cKey);
                    if (page === undefined) {
                        page = new Uint8Array(VIRTUAL_FS_PAGE_SIZE);
                    }
                    page.set(payload.subarray(srcOff, srcOff + take), pageOffset);
                    lruPut(cKey, page);
                    dirtyPages.set(pageStorageKey(this.path, pageIndex), page);
                    curPos += take;
                    srcOff += take;
                    remaining -= take;
                }
                const finalSize = Math.max(existing.size, writePos + payload.byteLength);
                const finalPageCount = Math.max(
                    existing.pageCount,
                    Math.ceil(finalSize / VIRTUAL_FS_PAGE_SIZE),
                );
                existing.size = finalSize;
                existing.pageCount = finalPageCount;
                dirtyMetas.set(this.path, { size: finalSize, paged: true, pageCount: finalPageCount });
                scheduleDirtyFlush();
                return;
            }
        }

        const newSize = Math.max(existing?.size ?? 0, writePos + payload.byteLength);
        const newPageCount = Math.ceil(newSize / VIRTUAL_FS_PAGE_SIZE);
        if (existing) {
            existing.size = newSize;
            if (existing.paged && newPageCount > existing.pageCount) {
                existing.pageCount = newPageCount;
            }
        }

        this.pendingAsyncWrites++;
        this.writeQueue = this.writeQueue.then(async () => {
            try {
                const meta = await ensurePaged(this.path);
                let remaining = payload.byteLength;
                let curPos = writePos;
                let srcOff = 0;
                while (remaining > 0) {
                    const pageIndex = Math.floor(curPos / VIRTUAL_FS_PAGE_SIZE);
                    const pageOffset = curPos - pageIndex * VIRTUAL_FS_PAGE_SIZE;
                    const take = Math.min(remaining, VIRTUAL_FS_PAGE_SIZE - pageOffset);
                    const page = (await readPage(this.path, pageIndex)).slice();
                    page.set(payload.subarray(srcOff, srcOff + take), pageOffset);
                    lruPut(pageCacheKey(this.path, pageIndex), page);
                    dirtyPages.set(pageStorageKey(this.path, pageIndex), page);
                    curPos += take;
                    srcOff += take;
                    remaining -= take;
                }
                const finalSize = Math.max(meta.size, writePos + payload.byteLength);
                const finalPageCount = Math.max(
                    meta.pageCount,
                    Math.ceil(finalSize / VIRTUAL_FS_PAGE_SIZE),
                );
                meta.size = finalSize;
                meta.pageCount = finalPageCount;
                dirtyMetas.set(this.path, { size: finalSize, paged: true, pageCount: finalPageCount });
                scheduleDirtyFlush();
            } finally {
                this.pendingAsyncWrites--;
            }
        });
    }

    // java.io.RandomAccessFile.getFD()Ljava/io/FileDescriptor;
    getFD(): FileDescriptor {
        return this.descriptor ??= new FileDescriptor(async () => {
            if (this.closed) {
                throw new SyncFailedException('sync failed');
            }
            if (this.opfs) {
                opfsFlush();
            } else {
                await this.writeQueue;
                await flushDirtySync();
            }
        });
    }

    // java.io.RandomAccessFile.close()V
    close(): void {
        this.closed = true;
        if (this.opfs !== null) {
            opfsClose(this.opfs);
            return;
        }
        void flushDirtySync();
    }
}

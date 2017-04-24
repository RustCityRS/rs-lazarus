// Copied by rs-lazarus from its std/src/web/opfs-fs.ts into the Old School RuneScape (rev 140)
// client (built 2017-04-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The client's files, kept in the Origin Private File System and read and written through
// FileSystemSyncAccessHandles. Java sees synchronous reads and writes. The page reads ahead
// and hands ordered batches of cache writes to the disk worker between dependent operations.
//
// The handles live in a worker: the disk worker (`disk-worker.ts`) for a client on the page's main
// thread, whose calls here go to it through shared memory (`useDiskWorker`, `disk-link.ts`), or the
// client's own worker when it runs in one.
//
// Each Java path is one file in the folder `lazarus-<namespace>`, named by the encoded path.
// Directories are not stored: like the IndexedDB store this replaces, they are the parents of
// files plus whatever `mkdirs` made in this session. Opening a sync handle is asynchronous, so the
// files that exist are opened at boot; one created later is kept in memory until its handle is open.
// Concurrent clients need independent writable sector files. The first uses the original folder;
// another leases a persistent copy, seeded from local files the first time that slot is used.

import type { DiskLink } from './disk-link';
import { fileMeta, normalizePath, recordParentDirs } from './virtual-fs';

/** The part of FileSystemSyncAccessHandle used here (in lib.webworker, not lib.dom). */
interface SyncAccessHandle {
    read(buffer: Uint8Array, options?: { at?: number }): number;
    write(buffer: Uint8Array, options?: { at?: number }): number;
    getSize(): number;
    truncate(size: number): void;
    flush(): void;
    close(): void;
}

interface SyncFileHandle extends FileSystemFileHandle {
    createSyncAccessHandle(): Promise<SyncAccessHandle>;
}

interface Entry {
    /** null while a new file's handle opens; its bytes are then in `pending` */
    handle: SyncAccessHandle | null;
    pending: Uint8Array | null;
    size: number;
    dirty: boolean;
}

/** The page shares one read window across all Java handles to the same disk-worker file. */
interface RemoteEntry {
    readonly id: number;
    readonly cacheFile: boolean;
    size: number;
    window: Uint8Array | null;
    windowStart: number;
    windowLength: number;
    nextRead: number;
}

const READ_AHEAD_BYTES = 64 * 1024;
const MAX_READ_AHEAD_BYTES = 256 * 1024;

export type OpfsFile = Entry | RemoteEntry;

const files = new Map<string, Entry>();
let root: FileSystemDirectoryHandle | null = null;
/** Holds this client's OPFS directory for the lifetime of its worker. */
let directoryLease: SyncAccessHandle | null = null;
/** background directory operations (creating, deleting), in the order they were asked for */
let background: Promise<void> = Promise.resolve();
/** Directory operations and periodic flushes that still need turns on the worker's event loop. */
let backgroundJobs = 0;
let flushTimer: ReturnType<typeof setTimeout> | null = null;

/** The disk worker holds the page's files and performs the underlying reads and writes. */
let disk: DiskLink | null = null;
/** On the page: the files opened so far through the disk worker. */
const remoteFiles = new Map<string, RemoteEntry>();

function isRemote(e: OpfsFile): e is RemoteEntry {
    return 'id' in e;
}

/**
 * Keeps the page's files through `link` from now on: the files the disk worker holds are `listing`
 * (path and size). They are flushed when the page is hidden or closed.
 */
export function useDiskWorker(link: DiskLink, listing: readonly (readonly [string, number])[]): void {
    disk = link;
    for (const [path, size] of listing) {
        fileMeta.set(path, { size, paged: false, pageCount: 0 });
        recordParentDirs(path);
    }
    if (typeof window !== 'undefined') {
        let closed = false;
        const flushOnHide = (closing: boolean) => {
            // A reload can deliver visibilitychange after pagehide has terminated the worker.
            if (closed) return;
            try {
                if (closing) {
                    closed = true;
                    link.terminate();
                } else {
                    link.flush();
                }
            } catch (error) {
                console.warn('[opfs] flush failed:', error);
            }
        };
        window.addEventListener('pagehide', (event) => flushOnHide(!event.persisted));
        document.addEventListener('visibilitychange', () => {
            if (document.hidden) flushOnHide(false);
        });
    }
}

/** OPFS paths and sizes sent by the disk worker when it is ready. */
export function opfsListing(): [string, number][] {
    return Array.from(files, ([path, entry]) => [path, entry.size]);
}

/** Whether the disk worker needs to service background file operations between page requests. */
export function opfsBusy(): boolean {
    return backgroundJobs > 0;
}

/** Runs `job` after the background operations asked for before it. */
function inBackground(job: () => Promise<void>): void {
    backgroundJobs++;
    background = background.then(job).finally(() => {
        backgroundJobs--;
    });
}

const FLUSH_DELAY_MS = 1000;

function entryName(path: string): string {
    return encodeURIComponent(path);
}

/** Whether this context can keep files in OPFS with synchronous access (a dedicated worker). */
export function opfsSupported(): boolean {
    return (
        typeof navigator !== 'undefined' &&
        typeof navigator.storage?.getDirectory === 'function' &&
        typeof (globalThis as { FileSystemSyncAccessHandle?: unknown }).FileSystemSyncAccessHandle !== 'undefined'
    );
}

export function opfsActive(): boolean {
    return root !== null || disk !== null;
}

/** Java paths are the encoded filenames in an OPFS directory (disk-worker OP_OPEN). */
async function listFiles(dir: FileSystemDirectoryHandle): Promise<[string, SyncFileHandle][]> {
    const out: [string, SyncFileHandle][] = [];
    for await (const [name, handle] of (dir as unknown as { entries(): AsyncIterable<[string, FileSystemHandle]> }).entries()) {
        if (handle.kind === 'file') out.push([name, handle as SyncFileHandle]);
    }
    return out;
}

/** An OPFS exclusive sync handle is released by the browser when its worker goes away. */
function heldByAnotherWorker(error: unknown): boolean {
    return error instanceof DOMException && error.name === 'NoModificationAllowedError';
}

/**
 * Seed a leased directory from the Java files already on disk. JS5 sector files can be hundreds
 * of MiB, so copy directly in the worker. A concurrent write can invalidate a File snapshot.
 * Reopen it at the same offset and reduce the chunk size while the source is changing.
 */
async function seedDirectory(source: FileSystemDirectoryHandle, dest: FileSystemDirectoryHandle): Promise<void> {
    const entries = await listFiles(source);
    const { FileReaderSync } = globalThis as { FileReaderSync?: new () => { readAsArrayBuffer(blob: Blob): ArrayBuffer } };
    const reader = FileReaderSync && new FileReaderSync();
    // Capture the indexes before the data they refer to (the client's JS5 sector files grow by appending).
    entries.sort(([a], [b]) => Number(/\.dat2?$/.test(a)) - Number(/\.dat2?$/.test(b)));
    for (const [name, handle] of entries) {
        let input: File;
        try {
            input = await handle.getFile();
        } catch (error) {
            if (error instanceof DOMException && error.name === 'NotFoundError') continue;
            throw error;
        }
        const limit = input.size;
        const target = await dest.getFileHandle(name, { create: true }) as SyncFileHandle;
        const writer = await target.createSyncAccessHandle();
        try {
            let at = 0;
            let retries = 0;
            while (at < Math.min(input.size, limit)) {
                const chunkSize = (4 * 1024 * 1024) >> Math.min(retries, 8);
                const chunk = input.slice(at, Math.min(at + chunkSize, limit));
                let bytes: ArrayBuffer;
                try {
                    bytes = reader ? reader.readAsArrayBuffer(chunk) : await chunk.arrayBuffer();
                } catch (error) {
                    if (!(error instanceof DOMException) || error.name !== 'NotReadableError' || ++retries > 12) throw error;
                    input = await handle.getFile();
                    continue;
                }
                if (bytes.byteLength !== chunk.size) throw new Error(`Short OPFS read copying ${name}`);
                const view = new Uint8Array(bytes);
                for (let offset = 0; offset < view.length;) {
                    const n = checkedWrite(writer, view.subarray(offset), at + offset, name);
                    if (n <= 0) throw new Error(`Short OPFS write copying ${name}`);
                    offset += n;
                }
                at += view.length;
                retries = 0;
            }
            checkedTruncate(writer, at, name);
            writer.flush();
        } finally {
            writer.close();
        }
    }
}

/** Open a complete Java filesystem together. An older client can still hold its OPFS files
 * without a directory lease. In that case release the partial set and use another slot. */
async function openDirectory(dir: FileSystemDirectoryHandle): Promise<Map<string, Entry> | null> {
    const opened = new Map<string, Entry>();
    try {
        for (const [name, file] of await listFiles(dir)) {
            const path = decodeURIComponent(name);
            const handle = await file.createSyncAccessHandle();
            const entry = { handle, pending: null, size: 0, dirty: false };
            opened.set(path, entry);
            entry.size = handle.getSize();
        }
        return opened;
    } catch (error) {
        for (const entry of opened.values()) entry.handle!.close();
        if (heldByAnotherWorker(error)) return null;
        throw error;
    }
}

/**
 * Opens the client's OPFS folder, migrating its IndexedDB store on first use. Concurrent clients
 * lease separate folders so their Java sector allocators cannot overwrite each other's data.
 */
export async function initOpfs(namespace: string, migrateFrom?: string): Promise<boolean> {
    if (!opfsSupported()) return false;
    try {
        const top = await navigator.storage.getDirectory();
        const primary = await top.getDirectoryHandle(`lazarus-${namespace}`, { create: true });
        const instances = await top.getDirectoryHandle('.lazarus-instances', { create: true });
        const slots = await instances.getDirectoryHandle(primary.name, { create: true });
        for (let slot = 0; ; slot++) {
            const marker = await slots.getFileHandle(`${slot}.lock`, { create: true }) as SyncFileHandle;
            try {
                directoryLease = await marker.createSyncAccessHandle();
            } catch (error) {
                if (heldByAnotherWorker(error)) continue;
                throw error;
            }
            const dir = slot === 0 ? primary : await slots.getDirectoryHandle(String(slot), { create: true });
            if (slot === 0 && migrateFrom !== undefined && (await listFiles(primary)).length === 0) {
                await migrateFromIndexedDb(primary, migrateFrom);
            } else if (slot !== 0 && directoryLease.getSize() === 0) {
                // Mark the copy ready only after every file is closed. An interrupted first copy is retried.
                await seedDirectory(primary, dir);
                checkedWrite(directoryLease, Uint8Array.of(1), 0, marker.name);
                directoryLease.flush();
            }
            const opened = await openDirectory(dir);
            if (opened !== null) {
                for (const [path, entry] of opened) {
                    files.set(path, entry);
                    fileMeta.set(path, { size: entry.size, paged: false, pageCount: 0 });
                    recordParentDirs(path);
                }
                root = dir;
                return true;
            }
            directoryLease.close();
            directoryLease = null;
        }
    } catch (e) {
        directoryLease?.close();
        directoryLease = null;
        console.warn('[opfs] not available:', e);
        return false;
    }
}

export function opfsHas(path: string): boolean {
    return files.has(path);
}

/** The open file at `path`, created empty if requested. */
export function opfsOpen(path: string, create: boolean): OpfsFile | null {
    const norm = normalizePath(path);
    if (disk !== null) return openRemote(disk, norm, create);
    const existing = files.get(norm);
    if (existing !== undefined) return existing;
    if (!create || root === null) return null;
    const entry: Entry = { handle: null, pending: new Uint8Array(0), size: 0, dirty: false };
    files.set(norm, entry);
    fileMeta.set(norm, { size: 0, paged: false, pageCount: 0 });
    recordParentDirs(norm);
    const dir = root;
    inBackground(async () => {
        try {
            const fh = (await dir.getFileHandle(entryName(norm), { create: true })) as SyncFileHandle;
            const h = await fh.createSyncAccessHandle();
            if (files.get(norm) !== entry) {
                // deleted meanwhile
                h.close();
                return;
            }
            const bytes = entry.pending!.subarray(0, entry.size);
            checkedTruncate(h, 0, norm);
            if (bytes.length > 0) checkedWrite(h, bytes, 0, norm);
            entry.handle = h;
            entry.pending = null;
            entry.dirty = true;
            scheduleFlush();
        } catch (e) {
            console.warn(`[opfs] could not create ${norm}:`, e);
        }
    });
    return entry;
}

function openRemote(link: DiskLink, norm: string, create: boolean): RemoteEntry | null {
    const known = remoteFiles.get(norm);
    if (known !== undefined) return known;
    const { id, size } = link.open(norm, create);
    if (id < 0) return null;
    const cacheFile = /(?:^|\/)main_file_cache\.(?:dat2?|idx\d+)$/.test(norm);
    const entry: RemoteEntry = { id, cacheFile, size, window: null, windowStart: 0, windowLength: 0, nextRead: -1 };
    remoteFiles.set(norm, entry);
    if (!fileMeta.has(norm)) {
        fileMeta.set(norm, { size, paged: false, pageCount: 0 });
        recordParentDirs(norm);
    }
    return entry;
}

/** RandomAccessFile.read on the page. Consecutive small reads share a disk-worker round trip. */
function readRemote(link: DiskLink, file: RemoteEntry, pos: number, out: Uint8Array): number {
    let done = 0;
    while (done < out.length) {
        const at = pos + done;
        const offset = at - file.windowStart;
        const left = out.length - done;
        if (offset >= 0 && offset < file.windowLength) {
            const n = Math.min(left, file.windowLength - offset);
            out.set(file.window!.subarray(offset, offset + n), done);
            done += n;
        } else if (at === file.nextRead && left < READ_AHEAD_BYTES && left < file.size - at) {
            // JS5 verifies long runs of adjacent sectors. Grow the window while the reader
            // consumes it end to end, and start small again after a seek.
            const sequential = file.windowLength > 0 && offset === file.windowLength;
            const ahead = sequential ? Math.min(file.windowLength * 2, MAX_READ_AHEAD_BYTES) : READ_AHEAD_BYTES;
            const capacity = Math.min(ahead, link.chunk, file.size - at);
            if (!file.window || file.window.length < capacity) file.window = new Uint8Array(capacity);
            file.windowLength = 0;
            const n = link.read(file.id, at, file.window, capacity);
            if (n <= 0) break;
            file.windowStart = at;
            file.windowLength = n;
            continue;
        } else {
            const n = link.read(file.id, at, out.subarray(done), Math.min(left, link.chunk));
            if (n <= 0) break;
            done += n;
        }
        file.nextRead = pos + done;
    }
    return done;
}

/** Reads up to `len` bytes at `pos` into `out[off..]`: the count, or -1 at the end of the file. */
export function opfsRead(e: OpfsFile, pos: number, out: Int8Array, off: number, len: number): number {
    if (pos >= e.size) return -1;
    const count = Math.min(len, e.size - pos);
    if (count <= 0) return 0;
    const view = new Uint8Array(out.buffer, out.byteOffset + off, count);
    if (isRemote(e)) return readRemote(disk!, e, pos, view);
    if (e.handle !== null) {
        let done = 0;
        while (done < count) {
            const n = e.handle.read(view.subarray(done), { at: pos + done });
            if (n <= 0) break;
            done += n;
        }
        return done;
    }
    view.set(e.pending!.subarray(pos, pos + count));
    return count;
}

const noop = (): void => {};

/**
 * Whether the worker's context is still alive. Chrome (158 at least) can resume a worker's JS after
 * destroying its context: a worker frozen in the middle of a task (its page frozen, as Chrome does to
 * background tabs) and then shut down (the page closed or discarded while frozen) runs its shutdown in
 * the freeze's nested event loop, then returns to the interrupted JS. The handles' connection to the
 * browser is gone by then, and a write() or truncate() dereferences it and crashes the whole renderer
 * process (STATUS_ACCESS_VIOLATION), taking every same-site tab with it. A destroyed context hands out
 * timer id 0. The JS can only be suspended at function entries and loop iterations, so a check right
 * before the call holds for the call.
 */
function contextAlive(): boolean {
    const id = setTimeout(noop, 1e7);
    clearTimeout(id);
    return id !== 0;
}

/** `h.write`, unless the worker's context is gone (see contextAlive). Every OPFS write goes through here. */
function checkedWrite(h: SyncAccessHandle, bytes: Uint8Array, at: number, path: string): number {
    const options = { at };
    if (!contextAlive()) throw new Error(`OPFS write after the worker was shut down: ${path}`);
    return h.write(bytes, options);
}

/** `h.truncate`, unless the worker's context is gone (see contextAlive). Every OPFS truncate goes through here. */
function checkedTruncate(h: SyncAccessHandle, size: number, path: string): void {
    if (!contextAlive()) throw new Error(`OPFS truncate after the worker was shut down: ${path}`);
    h.truncate(size);
}

export function opfsWrite(path: string, e: OpfsFile, pos: number, data: Int8Array | Uint8Array, off: number, len: number): void {
    if (len <= 0) return;
    const bytes = new Uint8Array(data.buffer, data.byteOffset + off, len);
    if (isRemote(e)) {
        if (pos < e.windowStart + e.windowLength && pos + len > e.windowStart) e.windowLength = 0;
        const link = disk!;
        for (let done = 0; done < len; ) {
            const n = Math.min(len - done, link.chunk);
            const range = bytes.subarray(done, done + n);
            if (e.cacheFile) link.writeCache(e.id, pos + done, range);
            else link.write(e.id, pos + done, range);
            done += n;
        }
    } else if (e.handle !== null) {
        let done = 0;
        while (done < len) {
            const n = checkedWrite(e.handle, bytes.subarray(done), pos + done, path);
            if (n <= 0) throw new Error(`OPFS write failed: ${path}`);
            done += n;
        }
        e.dirty = true;
        scheduleFlush();
    } else {
        const end = pos + len;
        if (end > e.pending!.length) {
            const grown = new Uint8Array(Math.max(end, e.pending!.length * 2, 4096));
            grown.set(e.pending!.subarray(0, e.size));
            e.pending = grown;
        }
        e.pending!.set(bytes, pos);
    }
    if (pos + len > e.size) setSize(path, e, pos + len);
}

export function opfsSetLength(path: string, e: OpfsFile, size: number): void {
    if (isRemote(e)) {
        e.windowLength = 0;
        disk!.setLength(e.id, size);
    } else if (e.handle !== null) {
        checkedTruncate(e.handle, size, path);
        e.dirty = true;
        scheduleFlush();
    } else if (size > e.pending!.length) {
        const grown = new Uint8Array(size);
        grown.set(e.pending!.subarray(0, e.size));
        e.pending = grown;
    } else if (size < e.size) {
        e.pending!.fill(0, size, e.size);
    }
    setSize(path, e, size);
}

function setSize(path: string, e: OpfsFile, size: number): void {
    e.size = size;
    const meta = fileMeta.get(path);
    if (meta !== undefined) meta.size = size;
    else fileMeta.set(path, { size, paged: false, pageCount: 0 });
}

/** The whole file, or undefined if it does not exist. */
export function opfsReadWhole(path: string): Int8Array | undefined {
    const e = opfsOpen(path, false);
    if (e === null) return undefined;
    const out = new Int8Array(e.size);
    opfsRead(e, 0, out, 0, e.size);
    return out;
}

/** Replaces the file's contents. */
export function opfsWriteWhole(path: string, data: Int8Array): boolean {
    const norm = normalizePath(path);
    const e = opfsOpen(norm, true);
    if (e === null) return false;
    opfsSetLength(norm, e, 0);
    opfsWrite(norm, e, 0, data, 0, data.length);
    return true;
}

export function opfsDelete(path: string): boolean {
    const norm = normalizePath(path);
    if (disk !== null) {
        const deleted = disk.delete(norm);
        const entry = remoteFiles.get(norm);
        if (entry) entry.windowLength = 0;
        remoteFiles.delete(norm);
        if (deleted) fileMeta.delete(norm);
        return deleted;
    }
    const e = files.get(norm);
    if (e === undefined || root === null) return false;
    files.delete(norm);
    fileMeta.delete(norm);
    e.handle?.close();
    const dir = root;
    inBackground(async () => {
        try {
            await dir.removeEntry(entryName(norm));
        } catch {
            // already gone
        }
    });
    return true;
}

function scheduleFlush(): void {
    if (flushTimer !== null) return;
    flushTimer = setTimeout(flushInBackground, FLUSH_DELAY_MS);
}

/** Give pending Java reads and writes a turn between periodic OPFS file flushes. */
async function flushInBackground(): Promise<void> {
    backgroundJobs++;
    try {
        for (const e of files.values()) {
            if (flushEntry(e)) await new Promise<void>((resolve) => setTimeout(resolve, 0));
        }
    } finally {
        backgroundJobs--;
        flushTimer = null;
        // A file already visited by this pass may have been written again while it yielded.
        for (const e of files.values()) {
            if (e.dirty) {
                scheduleFlush();
                break;
            }
        }
    }
}

/** FileSystemSyncAccessHandle.flush for one dirty Java file. */
function flushEntry(e: Entry): boolean {
    if (!e.dirty || e.handle === null) return false;
    try {
        e.handle.flush();
    } catch {
        // closed meanwhile
    }
    e.dirty = false;
    return true;
}

/** The worker must finish creating and deleting files before acknowledging a page flush. */
export async function flushWorkerFiles(): Promise<void> {
    await background;
    opfsFlush();
}

/** Flushes the page's disk link or the worker's open file handles. */
export function opfsFlush(): void {
    if (disk !== null) {
        disk.flush();
        return;
    }
    for (const e of files.values()) flushEntry(e);
}

/** Java handles share the OPFS file for its lifetime. Hand any last sectors to its worker on close. */
export function opfsClose(file: OpfsFile): void {
    if (isRemote(file) && file.cacheFile) disk!.drainWrites();
}

/**
 * Copies the files of the main-thread IndexedDB store (`virtual-fs.ts`: a `meta` store of
 * `{ size, paged, pageCount }`, small files in `files`, large ones as 64 KB pages `path#index` in
 * `pages`) into the OPFS folder, then deletes that database.
 */
async function migrateFromIndexedDb(dir: FileSystemDirectoryHandle, dbName: string): Promise<void> {
    if (typeof indexedDB === 'undefined') return;
    if (typeof indexedDB.databases === 'function') {
        const known = await indexedDB.databases().catch(() => []);
        if (!known.some((d) => d.name === dbName)) return;
    }
    const db = await new Promise<IDBDatabase | null>((resolve) => {
        const req = indexedDB.open(dbName);
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => resolve(null);
        req.onupgradeneeded = () => {
            // it did not exist: nothing to copy
            req.transaction?.abort();
            resolve(null);
        };
    });
    if (db === null) return;
    const get = <T>(store: string, key: string): Promise<T | undefined> =>
        new Promise((resolve) => {
            try {
                const req = db.transaction(store, 'readonly').objectStore(store).get(key);
                req.onsuccess = () => resolve(req.result as T | undefined);
                req.onerror = () => resolve(undefined);
            } catch {
                resolve(undefined);
            }
        });
    const metas = await new Promise<[string, { size: number; paged?: boolean; pageCount?: number }][]>((resolve) => {
        const out: [string, { size: number; paged?: boolean; pageCount?: number }][] = [];
        try {
            const cursor = db.transaction('meta', 'readonly').objectStore('meta').openCursor();
            cursor.onsuccess = () => {
                const c = cursor.result;
                if (c === null) return resolve(out);
                const v = c.value as { size?: unknown; paged?: unknown; pageCount?: unknown };
                if (typeof v?.size === 'number') {
                    out.push([String(c.key), { size: v.size, paged: Boolean(v.paged), pageCount: Number(v.pageCount ?? 0) }]);
                }
                c.continue();
            };
            cursor.onerror = () => resolve(out);
        } catch {
            resolve(out);
        }
    });
    const bytesOf = (v: unknown): Uint8Array | undefined =>
        v instanceof Uint8Array ? v : v instanceof Int8Array ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : v instanceof ArrayBuffer ? new Uint8Array(v) : undefined;
    let copied = 0;
    for (const [path, meta] of metas) {
        const fh = (await dir.getFileHandle(entryName(normalizePath(path)), { create: true })) as SyncFileHandle;
        const h = await fh.createSyncAccessHandle();
        try {
            if (meta.paged) {
                const pageSize = 64 * 1024;
                for (let p = 0; p < (meta.pageCount ?? 0); p++) {
                    const page = bytesOf(await get(`pages`, `${path}#${p}`));
                    const take = Math.min(pageSize, meta.size - p * pageSize);
                    if (page !== undefined && take > 0) checkedWrite(h, page.subarray(0, take), p * pageSize, path);
                }
            } else {
                const whole = bytesOf(await get('files', path));
                if (whole !== undefined) checkedWrite(h, whole.subarray(0, meta.size), 0, path);
            }
            checkedTruncate(h, meta.size, path);
            h.flush();
            copied++;
        } finally {
            h.close();
        }
    }
    db.close();
    if (copied === metas.length && copied > 0) {
        indexedDB.deleteDatabase(dbName);
    }
    console.info(`[opfs] copied ${copied} of ${metas.length} files from IndexedDB`);
}

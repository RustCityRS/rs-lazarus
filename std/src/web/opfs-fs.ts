// The client's files, kept in the Origin Private File System and read and written through
// FileSystemSyncAccessHandles: every operation is synchronous, as Java's file I/O is, and file
// contents stay on disk (only a file still being created is held in memory).
//
// The handles live in a worker: the disk worker (`disk-worker.ts`) for a client on the page's main
// thread, whose calls here go to it through shared memory (`useDiskWorker`, `disk-link.ts`), or the
// client's own worker when it runs in one.
//
// Each Java path is one file in the folder `lazarus-<namespace>`, named by the encoded path.
// Directories are not stored: like the IndexedDB store this replaces, they are the parents of
// files plus whatever `mkdirs` made in this session. Opening a sync handle is asynchronous, so the
// files that exist are opened at boot; one created later is kept in memory until its handle is open.
// A file another tab has open cannot be opened here and reads as missing.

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

/** A file of the disk worker's, as the page sees it: the worker's id for it, and its size. */
interface RemoteEntry {
    readonly id: number;
    size: number;
}

export type OpfsFile = Entry | RemoteEntry;

const files = new Map<string, Entry>();
/** files another tab holds open */
const locked = new Set<string>();
let root: FileSystemDirectoryHandle | null = null;
/** background directory operations (creating, deleting), in the order they were asked for */
let background: Promise<void> = Promise.resolve();
/** how many of those have not finished */
let backgroundJobs = 0;
let flushTimer: ReturnType<typeof setTimeout> | null = null;

/** On the page: the disk worker, which holds the files; every operation here goes to it. */
let disk: DiskLink | null = null;
/** On the page: the files opened so far through the disk worker. */
const remoteFiles = new Map<string, RemoteEntry>();

function isRemote(e: OpfsFile): e is RemoteEntry {
    return 'id' in e;
}

/**
 * Keeps the page's files through `link` from now on: the files the disk worker holds are `listing`
 * (path, size, held by another tab). They are flushed when the page is hidden or closed.
 */
export function useDiskWorker(link: DiskLink, listing: readonly (readonly [string, number, boolean])[]): void {
    disk = link;
    for (const [path, size, held] of listing) {
        fileMeta.set(path, { size, paged: false, pageCount: 0 });
        recordParentDirs(path);
        if (held) locked.add(path);
    }
    if (typeof window !== 'undefined') {
        window.addEventListener('pagehide', () => opfsFlush());
        document.addEventListener('visibilitychange', () => {
            if (document.hidden) opfsFlush();
        });
    }
}

/** In the disk worker: the files it holds, for the page (path, size, held by another tab). */
export function opfsListing(): [string, number, boolean][] {
    const out: [string, number, boolean][] = [];
    for (const [path, e] of files) out.push([path, e.size, false]);
    for (const path of locked) out.push([path, 0, true]);
    return out;
}

/** In the disk worker: whether a file is still being created or deleted in the background. */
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

/**
 * Opens the client's OPFS folder and every file in it. With `migrateFrom`, a folder that is still
 * empty first gets the files of the IndexedDB store of that name (the main-thread file store).
 */
export async function initOpfs(namespace: string, migrateFrom?: string): Promise<boolean> {
    if (!opfsSupported()) return false;
    try {
        const top = await navigator.storage.getDirectory();
        const dir = await top.getDirectoryHandle(`lazarus-${namespace}`, { create: true });
        let empty = true;
        for await (const _ of (dir as unknown as AsyncIterable<unknown>)) {
            empty = false;
            break;
        }
        if (empty && migrateFrom !== undefined) {
            await migrateFromIndexedDb(dir, migrateFrom);
        }
        for await (const [name, handle] of (dir as unknown as { entries(): AsyncIterable<[string, FileSystemHandle]> }).entries()) {
            if (handle.kind !== 'file') continue;
            const path = decodeURIComponent(name);
            try {
                const h = await (handle as SyncFileHandle).createSyncAccessHandle();
                const size = h.getSize();
                files.set(path, { handle: h, pending: null, size, dirty: false });
                fileMeta.set(path, { size, paged: false, pageCount: 0 });
                recordParentDirs(path);
            } catch {
                // another tab of the client has it open
                locked.add(path);
                fileMeta.set(path, { size: 0, paged: false, pageCount: 0 });
                recordParentDirs(path);
            }
        }
        root = dir;
        return true;
    } catch (e) {
        console.warn('[opfs] not available:', e);
        return false;
    }
}

export function opfsHas(path: string): boolean {
    return files.has(path);
}

export function opfsIsLocked(path: string): boolean {
    return locked.has(path);
}

/** The open file at `path`, created (empty) when `create` and missing. Null if missing or locked. */
export function opfsOpen(path: string, create: boolean): OpfsFile | null {
    const norm = normalizePath(path);
    if (disk !== null) return openRemote(disk, norm, create);
    const existing = files.get(norm);
    if (existing !== undefined) return existing;
    if (locked.has(norm) || !create || root === null) return null;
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
    if (locked.has(norm)) return null;
    const { id, size } = link.open(norm, create);
    if (id === -2) locked.add(norm);
    if (id < 0) return null;
    const entry: RemoteEntry = { id, size };
    remoteFiles.set(norm, entry);
    if (!fileMeta.has(norm)) {
        fileMeta.set(norm, { size, paged: false, pageCount: 0 });
        recordParentDirs(norm);
    }
    return entry;
}

/** Reads up to `len` bytes at `pos` into `out[off..]`: the count, or -1 at the end of the file. */
export function opfsRead(e: OpfsFile, pos: number, out: Int8Array, off: number, len: number): number {
    if (pos >= e.size) return -1;
    const count = Math.min(len, e.size - pos);
    if (count <= 0) return 0;
    const view = new Uint8Array(out.buffer, out.byteOffset + off, count);
    if (isRemote(e)) {
        const link = disk!;
        let done = 0;
        while (done < count) {
            const n = link.read(e.id, pos + done, view.subarray(done), Math.min(count - done, link.chunk));
            if (n <= 0) break;
            done += n;
        }
        return done;
    }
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
        const link = disk!;
        for (let done = 0; done < len; ) {
            const n = Math.min(len - done, link.chunk);
            link.write(e.id, pos + done, bytes.subarray(done, done + n));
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
    flushTimer = setTimeout(() => {
        flushTimer = null;
        opfsFlush();
    }, FLUSH_DELAY_MS);
}

/** Makes every write so far durable (also called when the page is hidden or closed). */
export function opfsFlush(): void {
    if (disk !== null) {
        try {
            disk.flush();
        } catch (e) {
            console.warn('[opfs] flush failed:', e);
        }
        return;
    }
    for (const e of files.values()) {
        if (e.dirty && e.handle !== null) {
            try {
                e.handle.flush();
            } catch {
                // closed meanwhile
            }
            e.dirty = false;
        }
    }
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

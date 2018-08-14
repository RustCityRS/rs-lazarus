// Copied by rs-lazarus from its std/src/web/virtual-fs.ts into the Old School RuneScape (rev 173)
// client (built 2018-08-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

const META_STORE = 'meta';
const FILES_STORE = 'files';
const PAGES_STORE = 'pages';
const DB_VERSION = 2;

export const DEFAULT_MAX_CACHE_BYTES = 64 * 1024 * 1024;
export const VIRTUAL_FS_PAGE_SIZE = 64 * 1024;
const PINNED_SMALL_FILE_LIMIT = 64 * 1024;
const MAX_PINNED_BYTES = 4 * 1024 * 1024;
const MAX_READ_BATCH = 32;
const MAX_WRITE_BATCH = 8;
const DIRTY_FLUSH_DELAY_MS = 50;
const DIRTY_FLUSH_PAGE_THRESHOLD = 16;

interface FileMeta {
    size: number;
    paged: boolean;
    pageCount: number;
}

export interface VirtualFsStats {
    readonly lruBytes: number;
    readonly maxCacheBytes: number;
    readonly pinnedBytes: number;
    readonly fileCount: number;
    readonly hits: number;
    readonly misses: number;
}

export const fileMeta = new Map<string, FileMeta>();
export const virtualDirs = new Set<string>();
export const ephemeralFiles = new Map<string, Int8Array>();
const pinnedFiles = new Map<string, Uint8Array>();
let pinnedBytes = 0;

// Bounded in-memory LRU byte cache (64 MB default, matching an OS page cache behind RandomAccessFile).
// Keys use `f:<path>` for whole files and `p:<path>#<pageIndex>` for 64 KB paged chunks.
export const lru = new Map<string, Uint8Array>();
let lruBytes = 0;
let maxCacheBytes = DEFAULT_MAX_CACHE_BYTES;
let cacheHits = 0;
let cacheMisses = 0;

const inFlightReads = new Map<string, Promise<Uint8Array | undefined>>();
export const dirtyPages = new Map<string, Uint8Array>();
export const dirtyMetas = new Map<string, FileMeta>();
let flushTimer: ReturnType<typeof setTimeout> | null = null;
let lastFlushTx: Promise<void> = Promise.resolve();
let lifecycleHooked = false;

let idb: IDBDatabase | null = null;
let txStore: IDBObjectStore | null = null;
let txStoreName = '';
let txMode: IDBTransactionMode = 'readonly';
let txOps = 0;
let initPromise: Promise<void> | null = null;

export function normalizePath(path: string): string {
    return path.replace(/\\/g, '/').replace(/\/+/g, '/');
}

export function recordParentDirs(normPath: string): void {
    let idx = normPath.lastIndexOf('/');
    while (idx > 0) {
        const dir = normPath.slice(0, idx);
        virtualDirs.add(dir);
        idx = dir.lastIndexOf('/');
    }
}

/** Old clients' sound scratch files (`sound0.wav`, `jingle0.mid`): kept in memory only. */
export function isEphemeralAudioScratch(normPath: string): boolean {
    const base = normPath.slice(normPath.lastIndexOf('/') + 1).toLowerCase();
    return /^sound\d+\.wav$/.test(base) || /^jingle\d+\.mid$/.test(base);
}

function fileCacheKey(path: string): string {
    return `f:${path}`;
}

export function pageStorageKey(path: string, pageIndex: number): string {
    return `${path}#${pageIndex}`;
}

export function pageCacheKey(path: string, pageIndex: number): string {
    return `p:${path}#${pageIndex}`;
}

function toOwnedUint8(data: Int8Array | Uint8Array): Uint8Array {
    const copy = new Uint8Array(data.length);
    for (let i = 0; i < data.length; i++) copy[i] = data[i] & 0xff;
    return copy;
}

function normalizeIdbBytes(val: unknown): Uint8Array | undefined {
    if (val instanceof Uint8Array) return val;
    if (val instanceof Int8Array) return new Uint8Array(val.buffer, val.byteOffset, val.byteLength);
    if (val instanceof ArrayBuffer) return new Uint8Array(val);
    return undefined;
}

export function lruGet(key: string): Uint8Array | undefined {
    const entry = lru.get(key);
    if (entry === undefined) return undefined;
    lru.delete(key);
    lru.set(key, entry);
    cacheHits++;
    return entry;
}

export function lruPut(key: string, data: Uint8Array): void {
    const existing = lru.get(key);
    if (existing !== undefined) {
        lruBytes -= existing.byteLength;
        lru.delete(key);
    }
    if (idb !== null && data.byteLength > maxCacheBytes) {
        return;
    }
    lru.set(key, data);
    lruBytes += data.byteLength;
    // Only evict when IndexedDB is available to serve cache misses cleanly.
    if (idb !== null) {
        evictLruIfNeeded();
    }
}

function lruDelete(key: string): void {
    const existing = lru.get(key);
    if (existing !== undefined) {
        lruBytes -= existing.byteLength;
        lru.delete(key);
    }
}

function evictLruIfNeeded(): void {
    while (lruBytes > maxCacheBytes) {
        const oldest = lru.keys().next();
        if (oldest.done) break;
        const key = oldest.value;
        // Flush pending dirty pages to IndexedDB before evicting any dirty page from memory
        if (key.startsWith('p:') && dirtyPages.has(key.slice(2))) {
            flushDirtySync();
        }
        const evicted = lru.get(key);
        lru.delete(key);
        if (evicted !== undefined) {
            lruBytes -= evicted.byteLength;
        }
    }
}

export function scheduleDirtyFlush(): void {
    if (idb === null) {
        dirtyPages.clear();
        dirtyMetas.clear();
        return;
    }
    if (dirtyPages.size >= DIRTY_FLUSH_PAGE_THRESHOLD) {
        flushDirtySync();
        return;
    }
    if (flushTimer === null) {
        flushTimer = setTimeout(() => {
            flushTimer = null;
            flushDirtySync();
        }, DIRTY_FLUSH_DELAY_MS);
    }
}

export function flushDirtySync(): Promise<void> {
    if (flushTimer !== null) {
        clearTimeout(flushTimer);
        flushTimer = null;
    }
    if (idb === null || (dirtyPages.size === 0 && dirtyMetas.size === 0)) {
        dirtyPages.clear();
        dirtyMetas.clear();
        return lastFlushTx;
    }
    const pagesBatch = Array.from(dirtyPages.entries());
    const metasBatch = Array.from(dirtyMetas.entries());
    dirtyPages.clear();
    dirtyMetas.clear();

    try {
        const tx = idb.transaction([PAGES_STORE, META_STORE], 'readwrite');
        const pagesStore = tx.objectStore(PAGES_STORE);
        const metaStore = tx.objectStore(META_STORE);
        for (const [k, page] of pagesBatch) {
            const req = pagesStore.put(page, k);
            req.onerror = (ev) => {
                ev.preventDefault();
                ev.stopPropagation();
            };
        }
        for (const [k, meta] of metasBatch) {
            const req = metaStore.put({ ...meta }, k);
            req.onerror = (ev) => {
                ev.preventDefault();
                ev.stopPropagation();
            };
        }
        lastFlushTx = new Promise<void>((resolve) => {
            tx.oncomplete = () => resolve();
            tx.onabort = () => resolve();
            tx.onerror = () => resolve();
        });
    } catch {
        // Ignore transient IndexedDB errors (e.g., private mode quota)
    }
    return lastFlushTx;
}

/** Flushes any coalesced dirty 64 KB pages and metadata to IndexedDB immediately. */
export function flushVirtualFs(): Promise<void> {
    return flushDirtySync();
}

function pinSmallFile(path: string, copy: Uint8Array): boolean {
    const prev = pinnedFiles.get(path);
    if (prev !== undefined) {
        pinnedBytes -= prev.byteLength;
        pinnedFiles.delete(path);
    }
    if (copy.byteLength <= PINNED_SMALL_FILE_LIMIT && pinnedBytes + copy.byteLength <= MAX_PINNED_BYTES) {
        pinnedFiles.set(path, copy);
        pinnedBytes += copy.byteLength;
        return true;
    }
    return false;
}

function unpinFile(path: string): void {
    const prev = pinnedFiles.get(path);
    if (prev !== undefined) {
        pinnedBytes -= prev.byteLength;
        pinnedFiles.delete(path);
    }
}

function submitIdb(
    storeName: string,
    mode: IDBTransactionMode,
    op: (store: IDBObjectStore) => IDBRequest,
): IDBRequest | null {
    if (idb === null) return null;
    const maxBatch = mode === 'readwrite' ? MAX_WRITE_BATCH : MAX_READ_BATCH;
    if (txStore !== null && txStoreName === storeName && txMode === mode && txOps < maxBatch) {
        try {
            const req = op(txStore);
            txOps++;
            return req;
        } catch {
            // Transaction already committed/inactive -- discard cached handle and open a fresh one
            txStore = null;
        }
    }
    try {
        const tx = idb.transaction(storeName, mode);
        const store = tx.objectStore(storeName);
        txStore = store;
        txStoreName = storeName;
        txMode = mode;
        txOps = 1;
        tx.oncomplete = tx.onabort = () => {
            if (txStore === store) txStore = null;
        };
        return op(store);
    } catch {
        return null;
    }
}

function putIdbValue(storeName: string, key: string, value: unknown): void {
    const req = submitIdb(storeName, 'readwrite', (store) => store.put(value, key));
    if (req !== null) {
        req.onerror = (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
        };
    }
}

function deleteIdbKey(storeName: string, key: string): void {
    const req = submitIdb(storeName, 'readwrite', (store) => store.delete(key));
    if (req !== null) {
        req.onerror = (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
        };
    }
}

function readIdbBytes(storeName: string, storageKey: string, cacheKey: string): Promise<Uint8Array | undefined> {
    const cached = lruGet(cacheKey);
    if (cached !== undefined) return Promise.resolve(cached);

    const existing = inFlightReads.get(cacheKey);
    if (existing !== undefined) return existing;

    cacheMisses++;
    if (idb === null) return Promise.resolve(undefined);

    const pending = new Promise<Uint8Array | undefined>((resolve) => {
        const req = submitIdb(storeName, 'readonly', (store) => store.get(storageKey));
        if (req === null) {
            inFlightReads.delete(cacheKey);
            resolve(undefined);
            return;
        }
        req.onsuccess = () => {
            const bytes = normalizeIdbBytes(req.result);
            if (inFlightReads.get(cacheKey) === pending) {
                inFlightReads.delete(cacheKey);
                if (bytes !== undefined) {
                    lruPut(cacheKey, bytes);
                }
                resolve(bytes);
            } else {
                resolve(lruGet(cacheKey) ?? bytes);
            }
        };
        req.onerror = (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            if (inFlightReads.get(cacheKey) === pending) {
                inFlightReads.delete(cacheKey);
                resolve(undefined);
            } else {
                resolve(lruGet(cacheKey));
            }
        };
    });
    inFlightReads.set(cacheKey, pending);
    return pending;
}

export function persistMeta(path: string, meta: FileMeta): void {
    fileMeta.set(path, meta);
    recordParentDirs(path);
    putIdbValue(META_STORE, path, meta);
}

function clearFilePages(path: string, oldPageCount: number): void {
    for (let i = 0; i < oldPageCount; i++) {
        const sKey = pageStorageKey(path, i);
        const cKey = pageCacheKey(path, i);
        dirtyPages.delete(sKey);
        lruDelete(cKey);
        inFlightReads.delete(cKey);
        deleteIdbKey(PAGES_STORE, sKey);
    }
}

/** Updates the in-memory LRU byte limit (default 64 MB) and evicts excess pages immediately. */
export function configureVirtualFsCacheLimit(bytes: number): void {
    maxCacheBytes = Math.max(VIRTUAL_FS_PAGE_SIZE, bytes | 0);
    if (idb !== null) {
        evictLruIfNeeded();
    }
}

export function getVirtualFsStats(): VirtualFsStats {
    return {
        lruBytes,
        maxCacheBytes,
        pinnedBytes,
        fileCount: fileMeta.size + ephemeralFiles.size,
        hits: cacheHits,
        misses: cacheMisses,
    };
}

/**
 * Opens the IndexedDB backing store (`lazarus-fs-<namespace>`) with a bounded 64 MB LRU page
 * cache. Only the lightweight `meta` manifest and small pinned files (≤ 64 KB) are hydrated
 * eagerly at boot; large paged files (e.g. `main_file_cache.dat2`) load 64 KB pages on demand.
 */
export function initVirtualFs(namespace = 'default', cacheLimitBytes = DEFAULT_MAX_CACHE_BYTES): Promise<void> {
    maxCacheBytes = Math.max(VIRTUAL_FS_PAGE_SIZE, cacheLimitBytes | 0);
    if (initPromise !== null) return initPromise;
    if (typeof indexedDB === 'undefined') {
        initPromise = Promise.resolve();
        return initPromise;
    }

    initPromise = new Promise<void>((resolve) => {
        try {
            const dbName = `lazarus-fs-${namespace}`;
            const req = indexedDB.open(dbName, DB_VERSION);
            req.onupgradeneeded = () => {
                const db = req.result;
                if (!db.objectStoreNames.contains(META_STORE)) {
                    db.createObjectStore(META_STORE);
                }
                if (!db.objectStoreNames.contains(FILES_STORE)) {
                    db.createObjectStore(FILES_STORE);
                }
                if (!db.objectStoreNames.contains(PAGES_STORE)) {
                    db.createObjectStore(PAGES_STORE);
                }
            };
            req.onerror = () => resolve();
            req.onsuccess = () => {
                idb = req.result;
                if (!lifecycleHooked && typeof window !== 'undefined') {
                    lifecycleHooked = true;
                    window.addEventListener('pagehide', () => {
                        void flushDirtySync();
                    });
                    if (typeof document !== 'undefined') {
                        document.addEventListener('visibilitychange', () => {
                            if (document.hidden) void flushDirtySync();
                        });
                    }
                }
                hydrateFromIndexedDb(idb).then(resolve, () => resolve());
            };
        } catch {
            resolve();
        }
    });
    return initPromise;
}

function hydrateFromIndexedDb(db: IDBDatabase): Promise<void> {
    return new Promise<void>((resolve) => {
        try {
            const tx = db.transaction([META_STORE, FILES_STORE], 'readonly');
            const metaStore = tx.objectStore(META_STORE);
            const filesStore = tx.objectStore(FILES_STORE);

            // 1. Hydrate lightweight metadata manifest (sizes & paging flags for all files)
            const metaCursor = metaStore.openCursor();
            metaCursor.onsuccess = () => {
                const cursor = metaCursor.result;
                if (cursor) {
                    const key = String(cursor.key);
                    const val = cursor.value as Partial<FileMeta> | undefined;
                    if (val && typeof val.size === 'number') {
                        fileMeta.set(key, {
                            size: val.size,
                            paged: Boolean(val.paged),
                            pageCount: typeof val.pageCount === 'number' ? val.pageCount : 0,
                        });
                        recordParentDirs(key);
                    }
                    cursor.continue();
                } else {
                    // 2. Hydrate small whole files (plus any legacy v1 `files` entries without meta)
                    const fileCursor = filesStore.openCursor();
                    fileCursor.onsuccess = () => {
                        const fCursor = fileCursor.result;
                        if (fCursor) {
                            const key = String(fCursor.key);
                            const bytes = normalizeIdbBytes(fCursor.value);
                            if (bytes !== undefined) {
                                if (!fileMeta.has(key)) {
                                    fileMeta.set(key, { size: bytes.byteLength, paged: false, pageCount: 0 });
                                    recordParentDirs(key);
                                }
                                if (!pinSmallFile(key, bytes)) {
                                    lruPut(fileCacheKey(key), bytes);
                                }
                            }
                            fCursor.continue();
                        } else {
                            resolve();
                        }
                    };
                    fileCursor.onerror = () => resolve();
                }
            };
            metaCursor.onerror = () => resolve();
        } catch {
            resolve();
        }
    });
}

export function readVirtualFile(path: string): Int8Array | undefined {
    const key = normalizePath(path);
    const eph = ephemeralFiles.get(key);
    if (eph !== undefined) return eph;
    const pinned = pinnedFiles.get(key);
    if (pinned !== undefined) {
        return new Int8Array(pinned.buffer, pinned.byteOffset, pinned.byteLength);
    }
    const cached = lruGet(fileCacheKey(key));
    if (cached !== undefined) {
        return new Int8Array(cached.buffer, cached.byteOffset, cached.byteLength);
    }
    const meta = fileMeta.get(key);
    if (meta && meta.paged) {
        // Assemble synchronously only if every page is currently resident in the LRU cache
        const out = new Int8Array(meta.size);
        let offset = 0;
        for (let p = 0; p < meta.pageCount; p++) {
            const page = lruGet(pageCacheKey(key, p));
            if (page === undefined) return undefined;
            const take = Math.min(page.byteLength, meta.size - offset);
            for (let i = 0; i < take; i++) out[offset + i] = (page[i] << 24) >> 24;
            offset += take;
        }
        return out;
    }
    return undefined;
}

export function writeVirtualFile(path: string, data: Int8Array): void {
    const key = normalizePath(path);
    recordParentDirs(key);
    if (isEphemeralAudioScratch(key)) {
        ephemeralFiles.set(key, data);
        return;
    }

    const prevMeta = fileMeta.get(key);
    const copy = toOwnedUint8(data);

    if (copy.byteLength <= PINNED_SMALL_FILE_LIMIT) {
        if (prevMeta?.paged) {
            clearFilePages(key, prevMeta.pageCount);
        }
        lruDelete(fileCacheKey(key));
        if (!pinSmallFile(key, copy)) {
            lruPut(fileCacheKey(key), copy);
        }
        persistMeta(key, { size: copy.byteLength, paged: false, pageCount: 0 });
        putIdbValue(FILES_STORE, key, copy);
        return;
    }

    // Store large files as fixed 64 KB pages so reads/writes stay bounded by the 64 MB LRU cache
    unpinFile(key);
    lruDelete(fileCacheKey(key));
    if (prevMeta && !prevMeta.paged) {
        deleteIdbKey(FILES_STORE, key);
    }
    const pageCount = Math.ceil(copy.byteLength / VIRTUAL_FS_PAGE_SIZE);
    if (prevMeta?.paged && prevMeta.pageCount > pageCount) {
        for (let p = pageCount; p < prevMeta.pageCount; p++) {
            const cKey = pageCacheKey(key, p);
            lruDelete(cKey);
            inFlightReads.delete(cKey);
            deleteIdbKey(PAGES_STORE, pageStorageKey(key, p));
        }
    }
    for (let p = 0; p < pageCount; p++) {
        const start = p * VIRTUAL_FS_PAGE_SIZE;
        const end = Math.min(copy.byteLength, start + VIRTUAL_FS_PAGE_SIZE);
        const page = new Uint8Array(VIRTUAL_FS_PAGE_SIZE);
        page.set(copy.subarray(start, end), 0);
        lruPut(pageCacheKey(key, p), page);
        putIdbValue(PAGES_STORE, pageStorageKey(key, p), page);
    }
    persistMeta(key, { size: copy.byteLength, paged: true, pageCount });
}

export function deleteVirtualFile(path: string): boolean {
    const key = normalizePath(path);
    const hadEph = ephemeralFiles.delete(key);
    const prevMeta = fileMeta.get(key);
    if (prevMeta === undefined) return hadEph;

    fileMeta.delete(key);
    dirtyMetas.delete(key);
    unpinFile(key);
    lruDelete(fileCacheKey(key));
    inFlightReads.delete(fileCacheKey(key));
    deleteIdbKey(META_STORE, key);
    if (prevMeta.paged) {
        clearFilePages(key, prevMeta.pageCount);
    } else {
        deleteIdbKey(FILES_STORE, key);
    }
    return true;
}

export async function readPage(path: string, pageIndex: number): Promise<Uint8Array> {
    const cKey = pageCacheKey(path, pageIndex);
    const cached = lruGet(cKey);
    if (cached !== undefined) return cached;
    const loaded = await readIdbBytes(PAGES_STORE, pageStorageKey(path, pageIndex), cKey);
    if (loaded !== undefined) return loaded;
    return new Uint8Array(VIRTUAL_FS_PAGE_SIZE);
}

export async function ensurePaged(path: string): Promise<FileMeta> {
    const meta = fileMeta.get(path);
    if (meta === undefined) {
        const fresh: FileMeta = { size: 0, paged: true, pageCount: 0 };
        persistMeta(path, fresh);
        return fresh;
    }
    if (meta.paged) return meta;

    // Promote an existing small whole file into 64 KB pages on RandomAccessFile write
    let whole: Uint8Array | undefined = pinnedFiles.get(path) ?? lruGet(fileCacheKey(path));
    if (whole === undefined && meta.size > 0) {
        whole = await readIdbBytes(FILES_STORE, path, fileCacheKey(path));
    }
    unpinFile(path);
    lruDelete(fileCacheKey(path));
    deleteIdbKey(FILES_STORE, path);

    const size = whole?.byteLength ?? meta.size;
    const pageCount = size > 0 ? Math.ceil(size / VIRTUAL_FS_PAGE_SIZE) : 0;
    for (let p = 0; p < pageCount; p++) {
        const start = p * VIRTUAL_FS_PAGE_SIZE;
        const end = Math.min(size, start + VIRTUAL_FS_PAGE_SIZE);
        const page = new Uint8Array(VIRTUAL_FS_PAGE_SIZE);
        if (whole !== undefined) {
            page.set(whole.subarray(start, end), 0);
        }
        lruPut(pageCacheKey(path, p), page);
        putIdbValue(PAGES_STORE, pageStorageKey(path, p), page);
    }
    const promoted: FileMeta = { size, paged: true, pageCount };
    persistMeta(path, promoted);
    return promoted;
}

/** A cache limit that holds every file: what `loadAllPages` needs. */
export const HOLD_ALL_BYTES = 0x7fffffff;
/** Whether every page is in memory (`loadAllPages`): a page not stored then reads as zeros. */
let holdingAll = false;

/**
 * Loads every page of every file into memory (with the cache limit HOLD_ALL_BYTES), so that reads
 * never wait: where there is no disk worker, a client's synchronous reads (RandomAccessFile) are
 * served from memory, and its writes go to memory and on to IndexedDB in the background.
 */
export function loadAllPages(): Promise<void> {
    const db = idb;
    if (db === null) return Promise.resolve();
    return new Promise<void>((resolve) => {
        const done = (): void => {
            holdingAll = true;
            resolve();
        };
        try {
            const cursorReq = db.transaction(PAGES_STORE, 'readonly').objectStore(PAGES_STORE).openCursor();
            cursorReq.onsuccess = () => {
                const c = cursorReq.result;
                if (c === null) return done();
                const key = String(c.key);
                const hash = key.lastIndexOf('#');
                const bytes = normalizeIdbBytes(c.value);
                if (hash > 0 && bytes !== undefined) {
                    const path = key.slice(0, hash);
                    const index = Number(key.slice(hash + 1));
                    const meta = fileMeta.get(path);
                    if (meta?.paged && index < meta.pageCount && !lru.has(pageCacheKey(path, index))) {
                        lruPut(pageCacheKey(path, index), bytes);
                    }
                }
                c.continue();
            };
            cursorReq.onerror = () => done();
        } catch {
            done();
        }
    });
}

/**
 * `ensurePaged` without waiting, for a file whose bytes are in memory: its pages, or null if its
 * bytes are not (and it must be promoted with `ensurePaged`).
 */
export function ensurePagedSync(path: string): FileMeta | null {
    const meta = fileMeta.get(path);
    if (meta === undefined || meta.paged) return meta ?? null;
    const whole = pinnedFiles.get(path) ?? lruGet(fileCacheKey(path));
    if (whole === undefined && meta.size > 0) return null;
    unpinFile(path);
    lruDelete(fileCacheKey(path));
    deleteIdbKey(FILES_STORE, path);
    const size = whole?.byteLength ?? meta.size;
    const pageCount = size > 0 ? Math.ceil(size / VIRTUAL_FS_PAGE_SIZE) : 0;
    for (let p = 0; p < pageCount; p++) {
        const start = p * VIRTUAL_FS_PAGE_SIZE;
        const page = new Uint8Array(VIRTUAL_FS_PAGE_SIZE);
        if (whole !== undefined) page.set(whole.subarray(start, Math.min(size, start + VIRTUAL_FS_PAGE_SIZE)), 0);
        lruPut(pageCacheKey(path, p), page);
        putIdbValue(PAGES_STORE, pageStorageKey(path, p), page);
    }
    const promoted: FileMeta = { size, paged: true, pageCount };
    persistMeta(path, promoted);
    return fileMeta.get(path) ?? promoted;
}

/**
 * `readRange` from memory alone, for Java's blocking reads where there is no OPFS (see
 * RandomAccessFile). Returns the number of bytes read (-1 at the end of the file), or `null` when
 * part of the range is not in memory: the missing pages are then loaded in the background (unless
 * every page is held, when a page not stored reads as zeros, as `readPage` has it).
 */
export function readRangeSync(path: string, pos: number, out: Int8Array, off: number, len: number): number | null {
    const eph = ephemeralFiles.get(path);
    if (eph !== undefined) {
        if (pos >= eph.length) return -1;
        const count = Math.min(len, eph.length - pos);
        for (let i = 0; i < count; i++) out[off + i] = eph[pos + i];
        return count;
    }
    const meta = fileMeta.get(path);
    if (meta === undefined || pos >= meta.size) return -1;
    const count = Math.min(len, meta.size - pos);
    if (count <= 0) return 0;
    if (!meta.paged) {
        const bytes = pinnedFiles.get(path) ?? lruGet(fileCacheKey(path));
        if (bytes === undefined) {
            void readIdbBytes(FILES_STORE, path, fileCacheKey(path));
            return null;
        }
        if (pos >= bytes.byteLength) return -1;
        const actual = Math.min(count, bytes.byteLength - pos);
        for (let i = 0; i < actual; i++) out[off + i] = (bytes[pos + i] << 24) >> 24;
        return actual;
    }
    const first = Math.floor(pos / VIRTUAL_FS_PAGE_SIZE);
    const last = Math.floor((pos + count - 1) / VIRTUAL_FS_PAGE_SIZE);
    let resident = true;
    for (let p = first; p <= last; p++) {
        if (!lru.has(pageCacheKey(path, p))) {
            if (holdingAll) {
                lruPut(pageCacheKey(path, p), new Uint8Array(VIRTUAL_FS_PAGE_SIZE));
                continue;
            }
            resident = false;
            void readPage(path, p).then((page) => {
                if (!lru.has(pageCacheKey(path, p))) lruPut(pageCacheKey(path, p), page);
            });
        }
    }
    if (!resident) return null;
    let done = 0;
    while (done < count) {
        const at = pos + done;
        const p = Math.floor(at / VIRTUAL_FS_PAGE_SIZE);
        const o = at - p * VIRTUAL_FS_PAGE_SIZE;
        const take = Math.min(count - done, VIRTUAL_FS_PAGE_SIZE - o);
        const page = lruGet(pageCacheKey(path, p))!;
        for (let i = 0; i < take; i++) out[off + done + i] = (page[o + i] << 24) >> 24;
        done += take;
    }
    return count;
}

export async function readRange(path: string, pos: number, out: Int8Array, off: number, len: number): Promise<number> {
    const eph = ephemeralFiles.get(path);
    if (eph !== undefined) {
        if (pos >= eph.length) return -1;
        const count = Math.min(len, eph.length - pos);
        for (let i = 0; i < count; i++) out[off + i] = eph[pos + i];
        return count;
    }

    const meta = fileMeta.get(path);
    if (meta === undefined || pos >= meta.size) return -1;
    const count = Math.min(len, meta.size - pos);
    if (count <= 0) return 0;

    if (!meta.paged) {
        let bytes: Uint8Array | undefined = pinnedFiles.get(path) ?? lruGet(fileCacheKey(path));
        if (bytes === undefined) {
            bytes = await readIdbBytes(FILES_STORE, path, fileCacheKey(path));
        }
        if (bytes === undefined || pos >= bytes.byteLength) return -1;
        const actual = Math.min(count, bytes.byteLength - pos);
        for (let i = 0; i < actual; i++) out[off + i] = (bytes[pos + i] << 24) >> 24;
        return actual;
    }

    let remaining = count;
    let curPos = pos;
    let dstOff = off;
    while (remaining > 0) {
        const pageIndex = Math.floor(curPos / VIRTUAL_FS_PAGE_SIZE);
        const pageOffset = curPos - pageIndex * VIRTUAL_FS_PAGE_SIZE;
        const take = Math.min(remaining, VIRTUAL_FS_PAGE_SIZE - pageOffset);
        const page = await readPage(path, pageIndex);
        for (let i = 0; i < take; i++) {
            out[dstOff + i] = (page[pageOffset + i] << 24) >> 24;
        }
        curPos += take;
        dstOff += take;
        remaining -= take;
    }
    return count;
}

// Copied by rs-lazarus from its std/src/web/disk-link.ts into the Old School RuneScape (rev 222)
// client (built 2024-05-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The page's side of its disk worker (`disk-worker.ts`): Java's file I/O is synchronous, and the page's
// thread can neither read OPFS synchronously nor block. Shared memory carries synchronous file
// operations and lets the page hand off cache writes while the worker persists the previous batch.

import {
    DiskWorkerStatus,
    CTL_BYTES,
    DATA_BYTES,
    DONE,
    F64_OFFSET,
    F_POS,
    F_SIZE,
    FAILED,
    ID,
    IDLE,
    LEN,
    OP,
    OP_CREATE,
    OP_DELETE,
    OP_FLUSH,
    OP_OPEN,
    OP_READ,
    OP_SET_LENGTH,
    OP_WRITE,
    OP_WRITE_BATCH,
    REQUEST,
    RESULT,
    STATE,
    type DiskWorkerReply,
    type DiskWorkerStart,
} from './disk-protocol';
import { CACHE_BATCH_BYTES, DiskWriteBatch } from './disk-write-batch';
// The worker's program, which the bundler builds from `disk-worker.ts` and bakes into client.js as
// LAZARUS_DISK_WORKER (this re-export only makes the module part of the client's runtime).
export type { DiskWorkerProgram } from './disk-worker';

declare const LAZARUS_DISK_WORKER: string | undefined;

/** How long the page waits for one operation before taking the worker as gone. */
const CALL_TIMEOUT_MS = 15_000;

export class DiskLink {
    private readonly ctl: Int32Array;
    private readonly f64: Float64Array;
    private readonly data: Uint8Array;
    private readonly encoder = new TextEncoder();
    private readonly decoder = new TextDecoder();
    private queued: DiskWriteBatch;
    private sent: DiskWriteBatch;
    private scheduled = false;

    constructor(
        private readonly worker: Worker,
        ctl: SharedArrayBuffer,
        data: SharedArrayBuffer,
    ) {
        this.ctl = new Int32Array(ctl, 0, F64_OFFSET / 4);
        this.f64 = new Float64Array(ctl, F64_OFFSET, 2);
        this.data = new Uint8Array(data);
        const capacity = Math.min(CACHE_BATCH_BYTES, this.data.length);
        this.queued = new DiskWriteBatch(capacity);
        this.sent = new DiskWriteBatch(capacity);
        worker.onmessage = (event) => {
            if (event.data?.t === DiskWorkerStatus.Wrote) {
                this.publishReadyWrites();
            }
        };
    }

    /** The largest read or write one call carries. */
    get chunk(): number {
        return this.data.length;
    }

    /** Opens `path` and returns its id and size, or -1 for a missing file. */
    open(path: string, create: boolean): { id: number; size: number } {
        this.drainWrites();
        const len = this.putPath(path);
        const id = this.call(create ? OP_CREATE : OP_OPEN, 0, len);
        return { id, size: this.f64[F_SIZE] };
    }

    /** Reads up to `len` (at most `chunk`) bytes at `pos` into `out[off..]`: the count, -1 at the end. */
    read(id: number, pos: number, out: Uint8Array, len: number): number {
        this.drainWrites();
        this.f64[F_POS] = pos;
        const n = this.call(OP_READ, id, len);
        if (n > 0) {
            out.set(this.data.subarray(0, n));
        }
        return n;
    }

    /** Writes `bytes` (at most `chunk`) at `pos`. */
    write(id: number, pos: number, bytes: Uint8Array): void {
        this.drainWrites();
        this.data.set(bytes);
        this.f64[F_POS] = pos;
        this.call(OP_WRITE, id, bytes.length);
    }

    /** Cache sectors and indexes can share a worker request. Only a full second batch or a
     * dependent operation has to wait while the worker is writing the first. */
    writeCache(id: number, pos: number, bytes: Uint8Array): void {
        if (this.sent.length && Atomics.load(this.ctl, STATE) === IDLE) {
            this.finishBatch();
        }
        let done = this.queued.append(id, pos, bytes);
        while (done < bytes.length) {
            this.publishWrites();
            const rest = bytes.subarray(done);
            const n = this.queued.append(id, pos + done, rest);
            if (n === 0) {
                // A mailbox smaller than one batch record can still carry a plain write.
                this.write(id, pos + done, rest);
                return;
            }
            done += n;
        }
        if (!this.scheduled) {
            this.scheduled = true;
            setTimeout(() => {
                this.scheduled = false;
                this.publishReadyWrites();
            }, 0);
        }
    }

    /** Complete earlier writes before another operation can use their files or the shared mailbox. */
    drainWrites(): void {
        this.publishWrites();
        this.finishBatch();
    }

    private publishReadyWrites(): void {
        // A completion message can arrive after a synchronous caller has already reused the mailbox.
        if (this.sent.length && Atomics.load(this.ctl, STATE) !== DONE) {
            return;
        }
        try {
            this.publishWrites();
        } catch (error) {
            console.warn('[disk] could not write the cache:', error);
        }
    }

    private publishWrites(): void {
        this.finishBatch();
        if (!this.queued.length) {
            return;
        }
        const spare = this.sent;
        this.sent = this.queued;
        this.queued = spare;
        this.startBatch();
    }

    private startBatch(): void {
        this.data.set(this.sent.bytes.subarray(0, this.sent.length));
        this.start(OP_WRITE_BATCH, 0, this.sent.length);
    }

    private finishBatch(): void {
        if (!this.sent.length) {
            return;
        }
        // A failed request leaves the mailbox idle and the original batch intact. Replaying its
        // positional writes is safe because every subsequent file operation passes this barrier.
        if (Atomics.load(this.ctl, STATE) === IDLE) {
            this.startBatch();
        }
        this.waitForResult(OP_WRITE_BATCH);
        this.sent.length = 0;
    }

    setLength(id: number, size: number): void {
        this.drainWrites();
        this.f64[F_SIZE] = size;
        this.call(OP_SET_LENGTH, id, 0);
    }

    delete(path: string): boolean {
        this.drainWrites();
        return this.call(OP_DELETE, 0, this.putPath(path)) === 1;
    }

    flush(): void {
        this.drainWrites();
        this.call(OP_FLUSH, 0, 0);
    }

    private putPath(path: string): number {
        const bytes = this.encoder.encode(path);
        this.data.set(bytes);
        return bytes.length;
    }

    private call(op: number, id: number, len: number): number {
        this.start(op, id, len);
        return this.waitForResult(op);
    }

    private start(op: number, id: number, len: number): void {
        const ctl = this.ctl;
        ctl[OP] = op;
        ctl[ID] = id;
        ctl[LEN] = len;
        ctl[FAILED] = 0;
        Atomics.store(ctl, STATE, REQUEST);
        Atomics.notify(ctl, STATE);
    }

    private waitForResult(op: number): number {
        const ctl = this.ctl;
        let spins = 0;
        let since = 0;
        while (Atomics.load(ctl, STATE) !== DONE) {
            if ((++spins & 0xfff) === 0) {
                const now = performance.now();
                if (since === 0) {
                    since = now;
                } else if (now - since > CALL_TIMEOUT_MS) {
                    throw new Error(`[disk] the disk worker did not answer (operation ${op})`);
                }
            }
        }
        const result = ctl[RESULT];
        const failed = ctl[FAILED] !== 0;
        Atomics.store(ctl, STATE, IDLE);
        if (failed) {
            // (TextDecoder takes no view of shared memory: copy it out first)
            throw new Error(this.decoder.decode(this.data.slice(0, result)));
        }
        return result;
    }

    terminate(): void {
        try {
            this.flush();
        } finally {
            this.worker.terminate();
        }
    }
}

/**
 * Starts the disk worker on the OPFS folder `lazarus-<namespace>` (an empty one first gets the
 * files of the IndexedDB store `migrateFrom`). Null where it cannot run: no shared memory (the
 * page is not cross-origin isolated), no OPFS with synchronous access in workers, or a bundle
 * without the worker's program.
 */
export async function startDiskWorker(
    namespace: string,
    migrateFrom: string,
): Promise<{ link: DiskLink; files: readonly (readonly [string, number])[] } | null> {
    if (
        typeof LAZARUS_DISK_WORKER !== 'string' ||
        typeof SharedArrayBuffer === 'undefined' ||
        typeof Worker === 'undefined' ||
        !(globalThis as { crossOriginIsolated?: boolean }).crossOriginIsolated
    ) {
        return null;
    }
    const ctl = new SharedArrayBuffer(CTL_BYTES);
    const data = new SharedArrayBuffer(DATA_BYTES);
    const url = URL.createObjectURL(new Blob([LAZARUS_DISK_WORKER], { type: 'text/javascript' }));
    let worker: Worker;
    try {
        // The bundler emits the worker as an ES module (it can read `import.meta`).
        worker = new Worker(url, { type: 'module' });
    } catch (e) {
        URL.revokeObjectURL(url);
        console.warn('[disk] could not start the disk worker:', e);
        return null;
    }
    const reply = await new Promise<DiskWorkerReply>((resolve) => {
        worker.onmessage = (e: MessageEvent) => resolve(e.data as DiskWorkerReply);
        worker.onerror = (e) => {
            console.warn('[disk] the disk worker failed:', e.message);
            resolve({ t: DiskWorkerStatus.Failed });
        };
        const start: DiskWorkerStart = { ctl, data, namespace, migrateFrom };
        worker.postMessage(start);
    });
    URL.revokeObjectURL(url);
    worker.onmessage = null;
    if (reply.t !== DiskWorkerStatus.Ready) {
        worker.terminate();
        return null;
    }
    return { link: new DiskLink(worker, ctl, data), files: reply.files };
}

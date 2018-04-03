// Copied by rs-lazarus from its std/src/web/disk-worker.ts into the Old School RuneScape (rev 168)
// client (built 2018-04-03), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The disk worker: holds the client's files in OPFS with synchronous access (`opfs-fs.ts`, as a
// client hosted in a worker uses it) and serves the page's file operations through shared memory
// (`disk-protocol.ts`; the page's side is `disk-link.ts`). The bundler builds it on its own, with an
// entry that calls `runDiskWorker`, and bakes it into client.js.
//
// It serves bursts over shared memory. Once idle, an asynchronous atomic wait leaves its event
// loop free for OPFS file creation, deletion and periodic flushes.

import {
    DiskWorkerStatus,
    DONE,
    F64_OFFSET,
    F_POS,
    F_SIZE,
    FAILED,
    ID,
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
import { visitDiskWrites } from './disk-write-batch';
import {
    flushWorkerFiles,
    initOpfs,
    opfsBusy,
    opfsDelete,
    opfsListing,
    opfsOpen,
    opfsRead,
    opfsSetLength,
    opfsWrite,
    type OpfsFile,
} from './opfs-fs';

interface WorkerScope {
    onmessage: ((e: MessageEvent) => void) | null;
    postMessage(message: unknown): void;
}

/** A wait slice while background work is pending, and while idle. */
const BUSY_SLICE_MS = 1;
const IDLE_SLICE_MS = 50;
/** Requests served back to back before the event loop gets a turn. */
const REQUESTS_PER_TURN = 256;

/** Starts serving: the page's first message (a DiskWorkerStart) says what. */
export function runDiskWorker(): void {
    const scope = globalThis as unknown as WorkerScope;
    scope.onmessage = (e: MessageEvent) => {
        scope.onmessage = null;
        void serve(scope, e.data as DiskWorkerStart);
    };
}

export type DiskWorkerProgram = typeof runDiskWorker;

async function serve(scope: WorkerScope, start: DiskWorkerStart): Promise<void> {
    if (!(await initOpfs(start.namespace, start.migrateFrom))) {
        scope.postMessage({ t: DiskWorkerStatus.Failed } satisfies DiskWorkerReply);
        return;
    }
    scope.postMessage({ t: DiskWorkerStatus.Ready, files: opfsListing() } satisfies DiskWorkerReply);

    const ctl = new Int32Array(start.ctl, 0, F64_OFFSET / 4);
    const f64 = new Float64Array(start.ctl, F64_OFFSET, 2);
    const data = new Uint8Array(start.data);
    const decoder = new TextDecoder();
    const encoder = new TextEncoder();
    // OPFS reads and writes go through memory of this worker's own (shared memory is not taken everywhere)
    let scratch = new Uint8Array(64 * 1024);
    const ids: { path: string; file: OpfsFile }[] = [];
    const idOf = new Map<string, number>();
    const turn = yielder();

    const pathOf = (len: number): string => decoder.decode(data.slice(0, len));
    const scratchFor = (len: number): Uint8Array => {
        if (scratch.length < len) scratch = new Uint8Array(Math.max(len, scratch.length * 2));
        return scratch;
    };

    const handle = (): number => {
        const len = ctl[LEN];
        switch (ctl[OP]) {
            case OP_OPEN:
            case OP_CREATE: {
                const path = pathOf(len);
                const file = opfsOpen(path, ctl[OP] === OP_CREATE);
                if (file === null) return -1;
                let id = idOf.get(path);
                if (id === undefined || ids[id].file !== file) {
                    id = ids.length;
                    ids.push({ path, file });
                    idOf.set(path, id);
                }
                f64[F_SIZE] = file.size;
                return id;
            }
            case OP_READ: {
                const { file } = ids[ctl[ID]];
                const buf = scratchFor(len);
                const n = opfsRead(file, f64[F_POS], new Int8Array(buf.buffer, 0, len), 0, len);
                if (n > 0) data.set(buf.subarray(0, n));
                return n;
            }
            case OP_WRITE: {
                const { path, file } = ids[ctl[ID]];
                const buf = scratchFor(len);
                buf.set(data.subarray(0, len));
                opfsWrite(path, file, f64[F_POS], buf, 0, len);
                return 0;
            }
            case OP_WRITE_BATCH: {
                const bytes = scratchFor(len).subarray(0, len);
                bytes.set(data.subarray(0, len));
                visitDiskWrites(bytes, (id, pos, range) => {
                    const { path, file } = ids[id];
                    opfsWrite(path, file, pos, range, 0, range.length);
                });
                return 0;
            }
            case OP_SET_LENGTH: {
                const { path, file } = ids[ctl[ID]];
                opfsSetLength(path, file, f64[F_SIZE]);
                return 0;
            }
            case OP_DELETE: {
                const path = pathOf(len);
                idOf.delete(path);
                return opfsDelete(path) ? 1 : 0;
            }
            default:
                throw new Error(`unknown disk operation ${ctl[OP]}`);
        }
    };

    for (;;) {
        let served = 0;
        while (served < REQUESTS_PER_TURN) {
            const state = Atomics.load(ctl, STATE);
            if (state !== REQUEST) {
                const slice = served > 0 || opfsBusy() ? BUSY_SLICE_MS : IDLE_SLICE_MS;
                const result = Atomics.wait(ctl, STATE, state, slice);
                const next = Atomics.load(ctl, STATE);
                if (next !== REQUEST) {
                    if (served > 0 || result !== 'timed-out') break;
                    // The control word can change between load and waitAsync. Its value check
                    // also catches a request whose notification already happened.
                    if (typeof Atomics.waitAsync === 'function') {
                        const wake = Atomics.waitAsync(ctl, STATE, next);
                        if (wake.async) await wake.value;
                    } else {
                        await new Promise<void>((resolve) => setTimeout(resolve, 0));
                    }
                    continue;
                }
            }
            const op = ctl[OP];
            try {
                if (op === OP_FLUSH) {
                    await flushWorkerFiles();
                    ctl[RESULT] = 0;
                } else {
                    ctl[RESULT] = handle();
                }
            } catch (e) {
                const message = encoder.encode(`[disk] ${e instanceof Error ? e.message : String(e)}`);
                data.set(message);
                ctl[RESULT] = message.length;
                ctl[FAILED] = 1;
            }
            Atomics.store(ctl, STATE, DONE);
            if (op === OP_WRITE_BATCH) scope.postMessage({ t: DiskWorkerStatus.Wrote });
            served++;
        }
        await turn();
    }
}

/** A function whose promise resolves on the event loop's next task (no timer clamping). */
function yielder(): () => Promise<void> {
    const channel = new MessageChannel();
    let wake: (() => void) | null = null;
    channel.port1.onmessage = () => {
        const w = wake;
        wake = null;
        w?.();
    };
    return () =>
        new Promise<void>((resolve) => {
            wake = resolve;
            channel.port2.postMessage(0);
        });
}

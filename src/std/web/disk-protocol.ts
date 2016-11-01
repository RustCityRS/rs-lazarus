// Copied by rs-lazarus from its std/src/web/disk-protocol.ts into the Old School RuneScape (rev
// 125) client (built 2016-11-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The protocol between the page and its disk worker (`disk-worker.ts`, reached through `disk-link.ts`):
// one request at a time, in shared memory. The page writes a request's arguments, sets STATE to
// REQUEST and wakes the worker. Synchronous calls wait for DONE. A cache write batch can stay in
// flight while the game runs. The page consumes DONE before reusing the shared mailbox.
//
// Control block (`ctl`, CTL_BYTES): Int32 slots STATE, OP, ID, LEN, RESULT, FAILED, then two Float64
// slots at byte F64_OFFSET: F_POS (a file position) and F_SIZE (a file size). Data block (`data`,
// DATA_BYTES): a path (UTF-8, LEN bytes), the bytes to write or the bytes read, or an error message.

export const CTL_BYTES = 64;
export const DATA_BYTES = 1 << 20;
export const F64_OFFSET = 32;

// Int32 slots
export const STATE = 0;
export const OP = 1;
export const ID = 2;
export const LEN = 3;
export const RESULT = 4;
export const FAILED = 5;

// Float64 slots (from F64_OFFSET)
export const F_POS = 0;
export const F_SIZE = 1;

// STATE values
export const IDLE = 0;
export const REQUEST = 1;
export const DONE = 2;

// OP values
/** path in data (LEN bytes) -> RESULT: file id or -1 if missing; F_SIZE: size */
export const OP_OPEN = 1;
/** as OP_OPEN, creating the file (empty) when missing */
export const OP_CREATE = 2;
/** ID, F_POS, LEN -> RESULT: bytes read into data (-1 at the end of the file) */
export const OP_READ = 3;
/** ID, F_POS, LEN bytes in data */
export const OP_WRITE = 4;
/** ID, F_SIZE */
export const OP_SET_LENGTH = 5;
/** path in data (LEN bytes) -> RESULT: 1 if deleted */
export const OP_DELETE = 6;
/** makes every write so far durable */
export const OP_FLUSH = 7;
/** LEN bytes of ordered file writes encoded by DiskWriteBatch */
export const OP_WRITE_BATCH = 8;

/** The worker's first message: what the page sends to start it. */
export interface DiskWorkerStart {
    readonly ctl: SharedArrayBuffer;
    readonly data: SharedArrayBuffer;
    /** the files are in the OPFS folder `lazarus-<namespace>` */
    readonly namespace: string;
    /** an IndexedDB store (the main-thread file store) whose files an empty folder first gets */
    readonly migrateFrom: string;
}

/** The worker's answer with the paths and sizes it opened. */
export const enum DiskWorkerStatus {
    Ready,
    Failed,
    Wrote,
}

export type DiskWorkerReply =
    | { readonly t: DiskWorkerStatus.Ready; readonly files: readonly (readonly [string, number])[] }
    | { readonly t: DiskWorkerStatus.Failed };

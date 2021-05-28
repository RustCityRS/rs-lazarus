// Copied by rs-lazarus from its std/src/web/disk-write-batch.ts into the Old School RuneScape (rev
// 197) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Each record is a file id (i32), byte count (u32), file position (f64), then the bytes.
// Java reuses its sector header between writes, so the batch owns a copy of each range.
const HEADER = 16;
export const CACHE_BATCH_BYTES = 64 * 1024;

export class DiskWriteBatch {
    readonly bytes: Uint8Array;
    length = 0;
    private readonly view: DataView;
    private lastHeader = -1;
    private lastId = -1;
    private nextPosition = 0;

    constructor(capacity: number) {
        this.bytes = new Uint8Array(capacity);
        this.view = new DataView(this.bytes.buffer);
    }

    /** Copy as much as fits. Adjacent header and payload writes share a single OPFS write. */
    append(id: number, position: number, bytes: Uint8Array): number {
        const adjacent = this.length > 0 && id === this.lastId && position === this.nextPosition;
        const offset = this.length + (adjacent ? 0 : HEADER);
        const count = Math.min(bytes.length, this.bytes.length - offset);
        if (count <= 0) {
            return 0;
        }
        if (!adjacent) {
            this.lastHeader = this.length;
            this.view.setInt32(this.lastHeader, id, true);
            this.view.setFloat64(this.lastHeader + 8, position, true);
            this.lastId = id;
        }
        this.bytes.set(count === bytes.length ? bytes : bytes.subarray(0, count), offset);
        this.length = offset + count;
        this.nextPosition = position + count;
        this.view.setUint32(this.lastHeader + 4, this.length - this.lastHeader - HEADER, true);
        return count;
    }
}

/** Replay a published batch in order, including seeks, overwrites and switches between files. */
export function visitDiskWrites(bytes: Uint8Array, write: (id: number, position: number, bytes: Uint8Array) => void): void {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    for (let p = 0; p < bytes.length;) {
        const id = view.getInt32(p, true);
        const length = view.getUint32(p + 4, true);
        const position = view.getFloat64(p + 8, true);
        p += HEADER;
        if (length > bytes.length - p) throw new Error('Incomplete disk write batch');
        write(id, position, bytes.subarray(p, p + length));
        p += length;
    }
}

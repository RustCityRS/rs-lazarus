import { expect, spyOn, test } from 'bun:test';
import { RandomAccessFile } from '../src/java/io/RandomAccessFile';
import { ArrayIndexOutOfBoundsException } from '../src/java/lang/ArrayIndexOutOfBoundsException';
import { CRC32 } from '../src/java/util/zip/CRC32';
import { ObjectOps } from '../src/jvm';
import { setFiberPriority, sleepInternal } from '../src/jvm/thread-scheduler';
import { onNextBrowserTurn } from '../src/web/browser-turn';
import { DiskLink } from '../src/web/disk-link';
import {
    DiskWorkerStatus,
    CTL_BYTES, DONE, F64_OFFSET, F_POS, F_SIZE, FAILED, ID, LEN, OP, OP_CREATE, OP_DELETE, OP_FLUSH,
    OP_OPEN, OP_READ, OP_SET_LENGTH, OP_WRITE, OP_WRITE_BATCH, RESULT, STATE,
} from '../src/web/disk-protocol';
import { visitDiskWrites } from '../src/web/disk-write-batch';
import { opfsDelete, opfsFlush, opfsOpen, opfsRead, opfsSetLength, opfsWrite, useDiskWorker } from '../src/web/opfs-fs';

/** Wait for the disk link's pending timer to publish its write batch. */
const browserTurn = (): Promise<void> => new Promise(resolve => setTimeout(resolve, 0));

/** Wait until Java's pending browser-turn probe has cleared. */
const schedulerTurn = (): Promise<void> => new Promise(resolve => onNextBrowserTurn(resolve));

/**
 * A priority-1 `background` thread starts its time slice on a monitor at t=100, then at `at` asks for
 * the monitor again just before a `foreground` thread does: which of them gets it first.
 */
async function monitorOrder(clock: { mockReturnValue(value: number): unknown }, at: number): Promise<{ order: number[]; background: number; foreground: number }> {
    const previous = ObjectOps.fiber();
    const background = ObjectOps.allocFiber();
    const foreground = ObjectOps.allocFiber();
    const lock = {};
    try {
        setFiberPriority(background, 1);
        clock.mockReturnValue(100);
        await ObjectOps.monitorEnter(lock, background);
        ObjectOps.monitorExit(lock, background);
        clock.mockReturnValue(at);
        const order: number[] = [];
        const next = ObjectOps.monitorEnter(lock, background).then(() => {
            order.push(ObjectOps.fiber());
            ObjectOps.monitorExit(lock, background);
        });
        await ObjectOps.monitorEnter(lock, foreground);
        order.push(ObjectOps.fiber());
        ObjectOps.monitorExit(lock, foreground);
        await next;
        return { order, background, foreground };
    } finally {
        setFiberPriority(background, 5);
        ObjectOps.setFiber(previous);
    }
}

test('a background thread keeps the JS thread at a monitor while nothing else is waiting for it', async () => {
    await schedulerTurn();
    const clock = spyOn(performance, 'now');
    try {
        const { order, background, foreground } = await monitorOrder(clock, 110);
        expect(order).toEqual([background, foreground]);
    } finally {
        clock.mockRestore();
    }
});

test('a background thread yields at its next monitor once a sleeping thread is due, and resumes with its own fiber', async () => {
    await schedulerTurn();
    const clock = spyOn(performance, 'now').mockReturnValue(100);
    const sleeping = sleepInternal(5n);
    try {
        const { order, background, foreground } = await monitorOrder(clock, 110);
        expect(order).toEqual([foreground, background]);
    } finally {
        clock.mockRestore();
        await sleeping;
    }
});

test('a background thread yields at its next monitor once the browser has gone a display frame without a turn', async () => {
    await schedulerTurn();
    const clock = spyOn(performance, 'now');
    try {
        const { order, background, foreground } = await monitorOrder(clock, 120);
        expect(order).toEqual([foreground, background]);
    } finally {
        clock.mockRestore();
    }
});

test('RandomAccessFile read-ahead is shared across handles and sees writes and truncation', () => {
    const storage = new Uint8Array(160_000).map((_, i) => i & 255);
    const reads: number[] = [];
    let length = storage.length;
    const disk = {
        chunk: 65536,
        open: () => ({ id: 1, size: length }),
        read(_id: number, pos: number, out: Uint8Array, len: number) {
            reads.push(pos);
            const n = Math.min(length - pos, len);
            out.set(storage.subarray(pos, pos + n));
            return n;
        },
        write(_id: number, pos: number, bytes: Uint8Array) { storage.set(bytes, pos); },
        setLength(_id: number, size: number) { storage.fill(0, size, length); length = size; },
    };
    const path = '/cache-read-window';
    useDiskWorker(disk as unknown as DiskLink, [[path, length]]);
    const a = opfsOpen(path, false)!;
    const b = opfsOpen(path, false)!;
    const out = new Int8Array(521);
    for (let i = 0; i < 120; i++) {
        expect(opfsRead(a, i * 520, out, 1, 520)).toBe(520);
        expect(new Uint8Array(out.buffer).subarray(1)).toEqual(storage.subarray(i * 520, (i + 1) * 520));
    }
    expect(reads.length).toBe(2);
    opfsWrite(path, b, 2000, Uint8Array.of(17), 0, 1);
    expect(opfsRead(a, 2000, out, 0, 1)).toBe(1);
    expect(out[0]).toBe(17);
    opfsRead(a, 2001, out, 0, 1);
    opfsSetLength(path, b, 2010);
    expect(opfsRead(a, 2009, out, 0, 520)).toBe(1);
    expect(opfsRead(a, 2010, out, 0, 1)).toBe(-1);
    opfsSetLength(path, b, 8000);
    expect(opfsRead(a, 2050, out, 0, 1)).toBe(1);
    expect(out[0]).toBe(0);
});

test('a sequential OPFS scan grows its read window and a distant seek starts small again', () => {
    const reads: number[] = [];
    const size = 3 * 1024 * 1024;
    const disk = {
        chunk: 1024 * 1024,
        open: () => ({ id: 1, size }),
        read(_id: number, pos: number, out: Uint8Array, len: number) {
            reads.push(len);
            for (let i = 0; i < len; i++) out[i] = (pos + i) >>> 12;
            return len;
        },
    };
    const path = '/cache-sequential-scan';
    useDiskWorker(disk as unknown as DiskLink, [[path, size]]);
    const file = opfsOpen(path, false)!;
    const block = new Int8Array(4096);
    for (let i = 0; i < 200; i++) {
        expect(opfsRead(file, i * block.length, block, 0, block.length)).toBe(block.length);
        expect(block[0] & 255).toBe(i);
    }
    expect(reads).toEqual([4096, 65536, 131072, 262144, 262144, 262144]);
    opfsRead(file, 2 * 1024 * 1024, block, 0, block.length);
    opfsRead(file, 2 * 1024 * 1024 + block.length, block, 0, block.length);
    expect(reads.slice(-2)).toEqual([4096, 65536]);
});

/** Run the page's actual mailbox against an in-memory disk. A test may hold a batch in flight
 * and explicitly deliver its completion while the game continues to issue cache writes. */
function cacheMailbox(io: Pick<DiskLink, 'open' | 'write'> & Partial<Pick<DiskLink, 'read' | 'flush' | 'setLength' | 'delete' | 'terminate'>>) {
    const control = new SharedArrayBuffer(CTL_BYTES);
    const data = new SharedArrayBuffer(1 << 20);
    const ctl = new Int32Array(control, 0, F64_OFFSET / 4);
    const f64 = new Float64Array(control, F64_OFFSET, 2);
    const bytes = new Uint8Array(data);
    const decoder = new TextDecoder();
    const worker = { onmessage: null, terminate: () => io.terminate?.() } as unknown as Worker;
    const link = new DiskLink(worker, control, data);
    const batches: number[] = [];
    let hold = false;
    function complete() {
        const len = ctl[LEN];
        ctl[RESULT] = 0;
        try {
            switch (ctl[OP]) {
                case OP_OPEN:
                case OP_CREATE: {
                    const file = io.open(decoder.decode(bytes.slice(0, len)), ctl[OP] === OP_CREATE);
                    ctl[RESULT] = file.id;
                    f64[F_SIZE] = file.size;
                    break;
                }
                case OP_WRITE_BATCH:
                    visitDiskWrites(bytes.subarray(0, len), (id, pos, range) => io.write(id, pos, range));
                    break;
                case OP_WRITE: io.write(ctl[ID], f64[F_POS], bytes.subarray(0, len)); break;
                case OP_READ: ctl[RESULT] = io.read!(ctl[ID], f64[F_POS], bytes, len); break;
                case OP_SET_LENGTH: io.setLength!(ctl[ID], f64[F_SIZE]); break;
                case OP_FLUSH: io.flush!(); break;
                case OP_DELETE: ctl[RESULT] = Number(io.delete!(decoder.decode(bytes.slice(0, len)))); break;
            }
        } catch (error) {
            const message = new TextEncoder().encode(String(error));
            bytes.set(message);
            ctl[RESULT] = message.length;
            ctl[FAILED] = 1;
        }
        Atomics.store(ctl, STATE, DONE);
    }
    const notify = Atomics.notify;
    const mock = spyOn(Atomics, 'notify').mockImplementation((array, index, count) => {
        if (array.buffer !== control) return notify(array, index, count);
        if (ctl[OP] === OP_WRITE_BATCH) {
            batches.push(ctl[LEN]);
            if (hold) return 0;
        }
        complete();
        return 0;
    });
    useDiskWorker(link, []);
    return {
        batches,
        holdBatch: () => { hold = true; },
        releaseBatch: () => {
            hold = false;
            complete();
            worker.onmessage?.(new MessageEvent('message', { data: { t: DiskWorkerStatus.Wrote } }));
        },
        restore: () => mock.mockRestore(),
    };
}

test('JS5 sector headers and payloads share bounded worker requests and retain their bytes', async () => {
    const path = '/cache-download/main_file_cache.dat2';
    const chunk = 64 * 1024;
    const storage = new Uint8Array(520 * 256);
    const writes: number[] = [];
    const disk = {
        open: () => ({ id: 1, size: 0 }),
        write(_id: number, pos: number, bytes: Uint8Array) {
            writes.push(bytes.length);
            storage.set(bytes, pos);
        },
    };
    const mailbox = cacheMailbox(disk);
    try {
        const file = new RandomAccessFile(path, 'rw');
        const header = new Int8Array(8);
        const payload = new Int8Array(514);
        for (let sector = 0; sector < 256; sector++) {
            header.fill(sector);
            payload.fill(255 - sector, 1, 513);
            file.write(header);
            file.write(payload, 1, 512);
        }
        expect(file.length()).toBe(BigInt(storage.length));
        header.fill(0);
        payload.fill(0);
        await browserTurn();
        file.close();
        expect(mailbox.batches.length).toBe(3);
        expect(Math.max(...mailbox.batches)).toBeLessThanOrEqual(chunk);
        expect(writes.length).toBe(3);
        expect(Math.max(...writes)).toBeLessThanOrEqual(chunk);
        expect(writes.reduce((sum, bytes) => sum + bytes, 0)).toBe(storage.length);
        for (let sector = 0; sector < 256; sector++) {
            const at = sector * 520;
            expect(storage.subarray(at, at + 8).every(b => b === sector)).toBe(true);
            expect(storage.subarray(at + 8, at + 520).every(b => b === 255 - sector)).toBe(true);
        }
        const overwrite = new RandomAccessFile(path, 'rw');
        const large = new Int8Array(100_000).fill(-12);
        overwrite.seek(8192n);
        overwrite.write(large);
        large.fill(0);
        overwrite.close();
        expect(mailbox.batches.length).toBe(5);
        expect(storage.subarray(8192, 108192).every(b => b === 244)).toBe(true);
    } finally {
        mailbox.restore();
    }
});

test('buffered sectors respect seeks, other handles and files, truncation, close, flush and delete', async () => {
    const path = '/cache-ordering/main_file_cache.dat';
    const index = '/cache-ordering/main_file_cache.idx0';
    const storage = new Uint8Array(32).fill(99);
    const ops: string[] = [];
    let failIndex = false;
    const disk = {
        open: (p: string) => ({ id: p === path ? 1 : p === index ? 2 : 3, size: storage.length }),
        write(id: number, pos: number, bytes: Uint8Array) {
            if (failIndex && id === 2) throw new Error('disk full');
            ops.push(`write ${id} ${pos} ${bytes.length}`);
            if (id === 1) storage.set(bytes, pos);
        },
        read(_id: number, pos: number, out: Uint8Array, len: number) {
            ops.push('read');
            out.set(storage.subarray(pos, pos + len));
            return len;
        },
        setLength() { ops.push('truncate'); },
        flush() { ops.push('flush'); },
        delete() { ops.push('delete'); return true; },
    };
    const mailbox = cacheMailbox(disk);
    try {
        const a = new RandomAccessFile(path, 'rw');
        const b = new RandomAccessFile(path, 'rw');
        const idx = new RandomAccessFile(index, 'rw');
        const preferences = new RandomAccessFile('/cache-ordering/preferences', 'rw');
        a.write(Int8Array.of(1, 2, 3));
        b.seek(7n);
        b.write(Int8Array.of(4, 5));
        expect(ops).toEqual([]);
        a.seek(2n);
        const read = new Int8Array(7);
        a.readFully(read);
        expect([...read]).toEqual([3, 99, 99, 99, 99, 4, 5]);
        expect(ops).toEqual(['write 1 0 3', 'write 1 7 2', 'read']);
        a.write(6);
        idx.write(1);
        a.write(7);
        b.setLength(11n);
        expect(ops.slice(-4)).toEqual(['write 1 9 1', 'write 2 0 1', 'write 1 10 1', 'truncate']);
        a.write(8);
        a.close();
        expect(ops.at(-1)).toBe('write 1 11 1');
        b.write(9);
        idx.write(2);
        failIndex = true;
        expect(() => opfsFlush()).toThrow('disk full');
        failIndex = false;
        opfsFlush();
        expect(storage[9]).toBe(9);
        expect(ops.slice(-4)).toEqual(['write 1 9 1', 'write 1 9 1', 'write 2 1 1', 'flush']);
        b.write(10);
        preferences.write(1);
        expect(ops.slice(-2)).toEqual(['write 1 10 1', 'write 3 0 1']);
        b.write(11);
        expect(opfsDelete(path)).toBe(true);
        await browserTurn();
        expect(ops.slice(-2)).toEqual(['write 1 11 1', 'delete']);
    } finally {
        mailbox.restore();
    }
});

test('a busy worker lets the game queue the next cache write and its completion publishes that write', async () => {
    const writes: number[] = [];
    const mailbox = cacheMailbox({
        open: () => ({ id: 7, size: 0 }),
        write: (_id, _pos, bytes) => { writes.push(...bytes); },
    });
    try {
        const file = new RandomAccessFile('/cache-in-flight/main_file_cache.dat2', 'rw');
        mailbox.holdBatch();
        file.write(12);
        await browserTurn();
        expect(mailbox.batches.length).toBe(1);
        file.write(23);
        await browserTurn();
        expect(writes).toEqual([]);
        expect(mailbox.batches.length).toBe(1);
        mailbox.releaseBatch();
        file.close();
        expect(mailbox.batches.length).toBe(2);
        expect(writes).toEqual([12, 23]);
    } finally {
        mailbox.restore();
    }
});

test('refresh saves the final cache writes and ignores visibility events after the worker stops', async () => {
    const page = new EventTarget();
    const doc = Object.assign(new EventTarget(), { hidden: false });
    const prevWindow = Object.getOwnPropertyDescriptor(globalThis, 'window');
    const prevDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
    Object.defineProperty(globalThis, 'window', { configurable: true, value: page });
    Object.defineProperty(globalThis, 'document', { configurable: true, value: doc });
    const calls: string[] = [];
    const mailbox = cacheMailbox({
        open: () => ({ id: 1, size: 0 }),
        write: (_id, _pos, bytes) => { calls.push(`write ${bytes[0]}`); },
        flush: () => { calls.push('flush'); },
        terminate: () => { calls.push('stop'); },
    });
    try {
        const file = new RandomAccessFile('/refresh/main_file_cache.dat2', 'rw');
        file.write(1);
        doc.hidden = true;
        doc.dispatchEvent(new Event('visibilitychange'));
        expect(calls.splice(0)).toEqual(['write 1', 'flush']);

        // A document held in the back/forward cache keeps its worker for the next pageshow.
        page.dispatchEvent(Object.assign(new Event('pagehide'), { persisted: true }));
        page.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }));
        doc.hidden = false;
        doc.dispatchEvent(new Event('visibilitychange'));
        expect(calls.splice(0)).toEqual(['flush']);

        file.write(2);
        page.dispatchEvent(Object.assign(new Event('pagehide'), { persisted: false }));
        doc.hidden = true;
        doc.dispatchEvent(new Event('visibilitychange'));
        await browserTurn();
        expect(calls).toEqual(['write 2', 'flush', 'stop']);
    } finally {
        mailbox.restore();
        if (prevDocument) Object.defineProperty(globalThis, 'document', prevDocument);
        else Reflect.deleteProperty(globalThis, 'document');
        if (prevWindow) Object.defineProperty(globalThis, 'window', prevWindow);
        else Reflect.deleteProperty(globalThis, 'window');
    }
});

test('a worker flush waits for a new file to reach disk and for queued deletions', async () => {
    // A separate module instance models the worker's filesystem alongside the page's disk link.
    const module = '../src/web/opfs-fs.ts?worker-flush';
    const fs: typeof import('../src/web/opfs-fs') = await import(module);
    const open = Promise.withResolvers<void>();
    const remove = Promise.withResolvers<void>();
    const path = '/cache/preferences.dat';
    const bytes = Uint8Array.of(38, 12, 5);
    let durable: Uint8Array | undefined;
    let written: Uint8Array | undefined;
    const handle = {
        truncate() {},
        write(data: Uint8Array) {
            written = data.slice();
            return data.length;
        },
        flush() { durable = written; },
        close() {},
    };
    const dir = {
        name: 'test',
        entries: () => [],
        getDirectoryHandle: () => dir,
        getFileHandle: (name: string) => ({
            createSyncAccessHandle: async () => {
                if (name === encodeURIComponent(path)) await open.promise;
                return handle;
            },
        }),
        async removeEntry() {
            await remove.promise;
            durable = undefined;
        },
    };
    const storage = Object.getOwnPropertyDescriptor(navigator, 'storage');
    const syncHandle = Object.getOwnPropertyDescriptor(globalThis, 'FileSystemSyncAccessHandle');
    Object.defineProperty(navigator, 'storage', { configurable: true, value: { getDirectory: () => dir } });
    Object.defineProperty(globalThis, 'FileSystemSyncAccessHandle', { configurable: true, value: class {} });
    try {
        expect(await fs.initOpfs('test')).toBe(true);
        const file = fs.opfsOpen(path, true)!;
        fs.opfsWrite(path, file, 0, bytes, 0, bytes.length);
        fs.opfsClose(file);
        let flushed = false;
        const saving = fs.flushWorkerFiles().then(() => { flushed = true; });
        await browserTurn();
        expect(flushed).toBe(false);
        open.resolve();
        await saving;
        expect(durable).toEqual(bytes);

        expect(fs.opfsDelete(path)).toBe(true);
        flushed = false;
        const deleting = fs.flushWorkerFiles().then(() => { flushed = true; });
        await browserTurn();
        expect(flushed).toBe(false);
        remove.resolve();
        await deleting;
        expect(durable).toBeUndefined();
    } finally {
        open.resolve();
        remove.resolve();
        if (storage) Object.defineProperty(navigator, 'storage', storage);
        else Reflect.deleteProperty(navigator, 'storage');
        if (syncHandle) Object.defineProperty(globalThis, 'FileSystemSyncAccessHandle', syncHandle);
        else Reflect.deleteProperty(globalThis, 'FileSystemSyncAccessHandle');
    }
});

test('java.util.zip.CRC32 agrees on whole arrays, offsets, tails and incremental updates', () => {
    const crc = new CRC32();
    const ascii = Int8Array.from(new TextEncoder().encode('!123456789?'));
    crc.update(ascii, 1, 9);
    expect(crc.getValue()).toBe(0xcbf43926n);
    const bytes = Int8Array.from({ length: 511 }, (_, i) => i * 19);
    let expected = -1;
    for (const byte of bytes) {
        expected ^= byte & 255;
        for (let bit = 0; bit < 8; bit++) expected = (expected >>> 1) ^ ((expected & 1) ? 0xedb88320 : 0);
    }
    for (let split = 0; split < 18; split++) {
        crc.reset();
        crc.update(bytes, 0, split);
        crc.update(bytes, split, bytes.length - split);
        expect(crc.getValue()).toBe(BigInt(~expected >>> 0));
    }
    expect(() => crc.update(bytes, 1, bytes.length)).toThrow(ArrayIndexOutOfBoundsException);
});

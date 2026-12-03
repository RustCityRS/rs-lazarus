import { expect, spyOn, test } from 'bun:test';
import { ArrayIndexOutOfBoundsException } from '../src/java/lang/ArrayIndexOutOfBoundsException';
import { CRC32 } from '../src/java/util/zip/CRC32';
import { ObjectOps } from '../src/jvm/object';
import { setFiberPriority, sleepInternal } from '../src/jvm/thread-scheduler';
import type { DiskLink } from '../src/web/disk-link';
import { opfsOpen, opfsRead, opfsSetLength, opfsWrite, useDiskWorker } from '../src/web/opfs-fs';

/** A browser task: the scheduler's browser-turn probe runs, so the browser has just had a turn. */
const browserTurn = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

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
    await browserTurn();
    const clock = spyOn(performance, 'now');
    try {
        const { order, background, foreground } = await monitorOrder(clock, 110);
        expect(order).toEqual([background, foreground]);
    } finally {
        clock.mockRestore();
    }
});

test('a background thread yields at its next monitor once a sleeping thread is due, and resumes with its own fiber', async () => {
    await browserTurn();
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
    await browserTurn();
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

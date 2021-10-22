// Copied by rs-lazarus from its std/src/gpu/worker/ring.ts into the Old School RuneScape (rev 201)
// client (built 2021-10-22), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { onNextBrowserTurn } from '../../web/browser-turn';

export const WRAP = 0, PAYLOAD_CHUNK = 1, RESIZE = 3;

// A single producer and consumer. Positions count words modulo 2^32, independently of the
// physical wrap. Read advances only after the native finishes using the record's inline bytes.
/** Lost: set by a worker whose WebGPU device the browser dropped; the page then answers as for a lost device. */
export const enum Control { Write, Read, Presented, Failed, ReplyDone, Result, Lost }
const HEADER = 1024;
const ERROR_OFFSET = 32;

export class RenderRing {
    readonly control: Int32Array<SharedArrayBuffer>;
    readonly words: Int32Array<SharedArrayBuffer>;
    readonly floats: Float32Array<SharedArrayBuffer>;
    readonly bytes: Uint8Array<SharedArrayBuffer>;
    readonly mask: number;
    readonly inlineLimit: number;

    /** The graphics command FIFO, including control words and space for a worker exception. */
    constructor(readonly shared = new SharedArrayBuffer(HEADER + (1 << 20))) {
        this.control = new Int32Array(shared, 0, ERROR_OFFSET / 4);
        this.words = new Int32Array(shared, HEADER);
        if (this.words.length < 64 || (this.words.length & (this.words.length - 1)) !== 0) {
            throw new RangeError('Invalid render ring size');
        }
        this.floats = new Float32Array(shared, HEADER);
        this.bytes = new Uint8Array(shared, HEADER);
        this.mask = this.words.length - 1;
        this.inlineLimit = this.bytes.length / 2 - 64;
    }

    /** Makes worker failures visible even to a page waiting inside a synchronous native. */
    fail(error: unknown): void {
        const bytes = new Uint8Array(this.shared, ERROR_OFFSET, HEADER - ERROR_OFFSET);
        const message = new TextEncoder().encode(error instanceof Error ? error.message : String(error));
        const count = Math.min(bytes.length, Math.max(1, message.length));
        bytes.set(message.subarray(0, count));
        Atomics.store(this.control, Control.Failed, count);
        Atomics.notify(this.control, Control.Write);
    }

    /** Propagates an exception from replay instead of leaving a synchronous JNI call waiting. */
    check(): void {
        const size = Atomics.load(this.control, Control.Failed);
        if (size) {
            throw new Error('[render worker] ' + new TextDecoder().decode(new Uint8Array(this.shared, ERROR_OFFSET, size).slice()));
        }
    }

    /** The browser page cannot Atomics.wait. Only capacity, frame fences and synchronous results use this path. */
    waitFor(ready: () => boolean): void {
        const deadline = performance.now() + 15000;
        let spins = 0;
        while (!ready()) {
            if ((++spins & 4095) !== 0) {
                continue;
            }
            this.check();
            if (performance.now() > deadline) {
                // A late reply must never complete a subsequent readback into a different Java allocation.
                this.fail('timed out waiting for the renderer');
                this.check();
            }
        }
        this.check();
    }

    /** Consumes published records in FIFO order. Present ends this batch so the canvas can display the frame. */
    drain(consume: (code: number, at: number) => boolean): boolean {
        let read = Atomics.load(this.control, Control.Read) >>> 0;
        const end = Atomics.load(this.control, Control.Write) >>> 0;
        let released = read;
        while (read !== end) {
            const at = read & this.mask;
            const op = this.words[at];
            const length = op === WRAP ? this.words.length - at : this.words[at + 1];
            const presented = op !== WRAP && consume(op, at);
            read = (read + length) >>> 0;
            // Publish completed spans together. The producer can reclaim space during a large
            // batch without an atomic store competing with its writes after every GL state call.
            if (((read - released) >>> 0) >= 1024 || read === end || presented) {
                Atomics.store(this.control, Control.Read, read);
                released = read;
            }
            if (presented) {
                Atomics.add(this.control, Control.Presented, 1);
                return true;
            }
        }
        return false;
    }

    /** Reassembles the next consecutive chunk of an upload larger than the inline record limit. */
    readChunk(at: number, pending: Uint8Array | null): Uint8Array {
        const size = this.words[at + 2], offset = this.words[at + 3];
        const bytes = offset === 0 ? new Uint8Array(size) : pending!;
        const start = (at + 4) * 4, count = Math.min(size - offset, this.inlineLimit);
        bytes.set(this.bytes.subarray(start, start + count), offset);
        return bytes;
    }

    /** Sleeps on publication when idle and returns to the worker event loop after each swap. */
    async run(consume: (code: number, at: number) => boolean): Promise<void> {
        const ctl = this.control;
        const turn = new MessageChannel();
        let next: (() => void) | undefined;
        turn.port1.onmessage = () => next?.();
        try {
            for (;;) {
                this.check();
                if (this.drain(consume)) {
                    await new Promise<void>(resolve => {
                        next = resolve;
                        turn.port2.postMessage(0);
                    });
                } else {
                    const read = Atomics.load(ctl, Control.Read);
                    const wait = Atomics.waitAsync(ctl, Control.Write, read);
                    if (wait.async) {
                        await wait.value;
                    }
                }
            }
        } catch (error) {
            this.fail(error);
        } finally {
            turn.port1.close();
            turn.port2.close();
        }
    }
}

export class CommandWriter {
    private write = 0;
    private published = 0;
    private read = 0;
    private frames = 0;
    private scheduled = false;
    /** Publishes an entire batch with one release-store. A partially copied command is never visible. */
    readonly flush = (): void => {
        if (this.write === this.published) {
            return;
        }
        this.published = this.write;
        Atomics.store(this.ring.control, Control.Write, this.write);
        Atomics.notify(this.ring.control, Control.Write);
    };
    /** Flushes once when Java returns to the browser, even if earlier batches filled the ring. */
    private readonly endTask = (): void => {
        this.scheduled = false;
        this.flush();
    };

    /** The page is the sole producer of graphics commands for this renderer. */
    constructor(readonly ring: RenderRing) {
    }

    /** Publishes completed commands before waiting for the consumer to free their words. */
    private makeRoom(words: number): void {
        const capacity = this.ring.words.length;
        if (((this.write - this.read) >>> 0) + words <= capacity) {
            return;
        }
        this.flush();
        this.ring.waitFor(() => {
            this.read = Atomics.load(this.ring.control, Control.Read) >>> 0;
            return ((this.write - this.read) >>> 0) + words <= capacity;
        });
    }

    /** Keeps each record contiguous, including a wrap with only one word left at the end. */
    protected begin(code: number, words: number): number {
        let at = this.write & this.ring.mask;
        const tail = this.ring.words.length - at;
        if (words > tail) {
            this.makeRoom(tail);
            this.ring.words[at] = WRAP;
            this.write = (this.write + tail) >>> 0;
            at = 0;
        }
        this.makeRoom(words);
        this.ring.words[at] = code;
        this.ring.words[at + 1] = words;
        return at;
    }

    /** Makes sub-frame batches available during large uploads and flushes quiet tasks that have no Present. */
    protected finish(words: number): void {
        this.write = (this.write + words) >>> 0;
        if (((this.write - this.published) >>> 0) >= 4096) {
            this.flush();
        } else if (!this.scheduled) {
            this.scheduled = true;
            // The transpiled client awaits between draws within the same browser task.
            // A microtask here would publish each short run of natives as a separate batch.
            onNextBrowserTurn(this.endTask);
        }
    }

    /** Orders drawable size changes relative to Reset and the draws that used the previous size. */
    resize(handle: number, width: number, height: number, backingWidth: number, backingHeight: number): void {
        const at = this.begin(RESIZE, 7);
        this.ring.words.set([handle, width, height, backingWidth, backingHeight], at + 2);
        this.finish(7);
    }

    /** Streams a large snapshot through the FIFO in chunks, followed by the call that consumes it. */
    protected sendChunks(payload: Uint8Array): void {
        const ring = this.ring, size = payload.byteLength;
        for (let offset = 0; offset < size; offset += ring.inlineLimit) {
            const count = Math.min(size - offset, ring.inlineLimit);
            const length = 4 + Math.ceil(count / 4);
            const at = this.begin(PAYLOAD_CHUNK, length);
            ring.words[at + 2] = size;
            ring.words[at + 3] = offset;
            ring.bytes.set(payload.subarray(offset, offset + count), (at + 4) * 4);
            this.finish(length);
        }
    }

    /** Both graphics APIs let the game work ahead by up to two presented frames. */
    protected waitFrame(): void {
        this.flush();
        this.ring.waitFor(() => ((this.frames - Atomics.load(this.ring.control, Control.Presented)) >>> 0) < 2);
    }

    /** Publishes the submitted frame before returning to the client. */
    protected endFrame(): void {
        this.frames = (this.frames + 1) >>> 0;
        this.flush();
    }
}

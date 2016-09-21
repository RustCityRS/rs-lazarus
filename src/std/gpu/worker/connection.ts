// Copied by rs-lazarus from its std/src/gpu/worker/connection.ts into the Old School RuneScape (rev
// 122) client (built 2016-09-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderRing } from './ring';

declare const LAZARUS_RENDER_WORKER: string | undefined;
declare const LAZARUS_RENDER_APIS: number;

export const enum RenderCommand {
    Start,
    Attach,
    Reply,
}

export const enum RenderBackend {
    OpenGL = 1,
    DirectX = 2,
}

export interface RenderStart {
    t: RenderCommand.Start;
    backend: RenderBackend;
    commands: SharedArrayBuffer;
    reply: SharedArrayBuffer;
}

export interface RenderConnection {
    readonly worker: Worker;
    readonly ring: RenderRing;
    readonly reply: SharedArrayBuffer;
}

/** The first message to the embedded worker selects the renderer and supplies its shared FIFO. */
export function listenForRenderer(backends: Partial<Record<RenderBackend, (start: RenderStart) => Promise<void>>>): void {
    self.onmessage = (event: MessageEvent<RenderStart>) => {
        const message = event.data;
        const start = backends[message.backend];
        if (message.t !== RenderCommand.Start || !start) {
            self.postMessage(false);
            return;
        }
        self.onmessage = null;
        void start(message);
    };
}

/** A dedicated WebGPU renderer requires a transferable canvas and a shared command FIFO. */
export function renderWorkerAvailable(backend: RenderBackend): boolean {
    if (typeof LAZARUS_RENDER_APIS !== 'number' || !(LAZARUS_RENDER_APIS & backend) ||
        typeof LAZARUS_RENDER_WORKER !== 'string' || typeof window === 'undefined' || !globalThis.crossOriginIsolated ||
        typeof SharedArrayBuffer === 'undefined' || typeof Worker === 'undefined' || typeof OffscreenCanvas === 'undefined' || typeof HTMLCanvasElement === 'undefined' ||
        typeof HTMLCanvasElement.prototype.transferControlToOffscreen !== 'function' || typeof Atomics.waitAsync !== 'function') {
        return false;
    }
    return true;
}

/** Acquires worker WebGPU asynchronously at library load, before Java needs synchronous device creation. */
export async function connectRenderer(backend: RenderBackend): Promise<RenderConnection | null> {
    if (!renderWorkerAvailable(backend)) return null;
    const url = URL.createObjectURL(new Blob([LAZARUS_RENDER_WORKER!], { type: 'text/javascript' }));
    let worker: Worker | undefined;
    try {
        const ring = new RenderRing();
        const reply = new SharedArrayBuffer(64 * 1024, { maxByteLength: 256 * 1024 * 1024 });
        // The bundler emits the worker as an ES module (it can read `import.meta`).
        worker = new Worker(url, { type: 'module' });
        const renderer = worker;
        const ready = await new Promise<boolean>((resolve, reject) => {
            const timer = setTimeout(() => resolve(false), 15000);
            renderer.onmessage = event => { clearTimeout(timer); resolve(event.data === true); };
            renderer.onerror = event => { clearTimeout(timer); reject(new Error(event.message)); };
            renderer.postMessage({ t: RenderCommand.Start, backend, commands: ring.shared, reply } satisfies RenderStart);
        });
        if (!ready) { worker.terminate(); return null; }
        worker.onmessage = null;
        worker.onerror = event => ring.fail(event.message);
        return { worker, ring, reply };
    } catch (error) {
        worker?.terminate();
        console.warn('Render worker unavailable', backend, error);
        return null;
    } finally {
        URL.revokeObjectURL(url);
    }
}

/** Enlarges the synchronous reply area, including on engines with fixed-size shared buffers. */
export function growRenderReply(worker: Worker, ring: RenderRing, reply: SharedArrayBuffer, size: number): SharedArrayBuffer {
    if (size <= reply.byteLength) return reply;
    if (reply.growable && size <= reply.maxByteLength) {
        reply.grow(size);
        return reply;
    }
    const buffer = new SharedArrayBuffer(size);
    const ack = new Int32Array(new SharedArrayBuffer(4));
    worker.postMessage({ t: RenderCommand.Reply, buffer, ack });
    ring.waitFor(() => Atomics.load(ack, 0) !== 0);
    return buffer;
}

// Copied by rs-lazarus from its std/src/gpu/gl/render-worker.ts into the RuneScape 2 (rev 718)
// client (built 2012-05-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderCommand, type RenderStart } from '../worker/connection';
import ByteBuffer from '../../java/nio/ByteBuffer';
import { bufferByteView } from '../../java/nio/BufferBytes';
import { GLCapabilities, type GLContext, type GLDrawable } from '../GlTypes';
import { canvasSurface, ensureWebGpuDevice, WebGpuDrawableFactory, webGpuCapsProfile } from '..';
import { prepareWorkerReadback } from '../PixelReadback';
import WorkerGlCanvas, { transferredGlSurface } from '../WorkerGlCanvas';
import { FIRST_GL, GlControl, glOps } from './render-abi';
import { GlCommandReader } from './render-codec';
import { PAYLOAD_CHUNK, RESIZE, RenderRing } from '../worker/ring';

type Drawable = GLDrawable & { beginWorldDraw(): void; endWorldDraw(): void };
type GlMessage =
    | { t: RenderCommand.Reply; buffer: SharedArrayBuffer; ack: Int32Array<SharedArrayBuffer> }
    | { t: RenderCommand.Attach; id: number; canvas: OffscreenCanvas; sizes: Int32Array; params: Int32Array; ack: Int32Array<SharedArrayBuffer> };

class ReplayContext {
    readonly storage = new Map<number, ByteBuffer>();
    readonly driver: Record<string, (...args: any[]) => unknown>;
    /** gl*Pointer latches a position in storage shared by all interleaved attributes using this buffer. */
    readonly pointer = (id: number, capacity: number, position: number): ByteBuffer => {
        let buffer = this.storage.get(id);
        if (!buffer) {
            buffer = ByteBuffer.allocate(capacity);
            this.storage.set(id, buffer);
        }
        return buffer.position(position);
    };

    /** Retains the same GL object and vertex storage for the lifetime of this JOGL/jaggl context. */
    constructor(readonly context: GLContext) {
        const drv = 'driver' in context && typeof (context as { driver?: () => unknown }).driver === 'function'
            ? (context as { driver: () => unknown }).driver()
            : context.getGL();
        this.driver = drv as unknown as ReplayContext['driver'];
    }
}

/** Drawable lifecycle commands never take a client-memory vertex pointer. */
function noPointer(): never { throw new Error('OpenGL pointer outside a context'); }

export class GlReplay {
    readonly reader: GlCommandReader;
    private readonly bufferName = new Int32Array(1);
    private readonly displays = new Map<number, ReturnType<typeof transferredGlSurface> & { drawable: Drawable }>();
    private readonly contexts = new Map<number, ReplayContext>();
    /** Executes one ordered record, completing synchronous GL queries before advancing to the next draw. */
    readonly consume = (code: number, at: number): boolean => {
        if (code === PAYLOAD_CHUNK) {
            this.reader.chunk(at);
            return false;
        }
        const words = this.ring.words, id = words[at + 2];
        if (code === RESIZE) {
            const s = this.displays.get(id);
            if (s) {
                s.width = words[at + 3];
                s.height = words[at + 4];
                s.glBackingWidth = words[at + 5];
                s.glBackingHeight = words[at + 6];
            }
            return false;
        }
        const ctx = this.contexts.get(id);
        const op = glOps[code - FIRST_GL];
        const sync = op?.sync || code === GlControl.MakeCurrent;
        try {
            const a = this.reader.arguments(at, ctx?.pointer ?? noPointer);
            let result: unknown;
            if (op) {
                result = Reflect.apply(ctx!.driver[op.name], ctx!.driver, a);
            } else {
                switch (code) {
                    case GlControl.CreateContext:
                        this.contexts.set(a[0] as number, new ReplayContext(this.displays.get(id)!.drawable.createContext(null)));
                        break;
                    case GlControl.MakeCurrent:
                        result = ctx!.context.makeCurrent();
                        break;
                    case GlControl.Release:
                        ctx!.context.release();
                        break;
                    case GlControl.Destroy:
                        ctx!.context.destroy();
                        this.contexts.delete(id);
                        break;
                    case GlControl.Realize:
                        this.displays.get(id)!.drawable.setRealized(a[0] as boolean);
                        break;
                    case GlControl.Present:
                        this.displays.get(id)!.drawable.swapBuffers();
                        return true;
                    case GlControl.BeginWorld:
                        this.displays.get(id)!.drawable.beginWorldDraw();
                        break;
                    case GlControl.EndWorld:
                        this.displays.get(id)!.drawable.endWorldDraw();
                        break;
                    case GlControl.GenSingleBuffer:
                        ctx!.driver.glGenBuffersARB(1, this.bufferName, 0);
                        break;
                    case GlControl.DropDrawable:
                        this.displays.get(id)!.surface.dispose();
                        this.displays.delete(id);
                        break;
                    case GlControl.UpdateStorage: {
                        const buffer = ctx!.storage.get(a[0] as number)!;
                        bufferByteView(buffer, 0, buffer.capacity()).set(a[2] as Uint8Array, a[1] as number);
                        break;
                    }
                    case GlControl.DropStorage:
                        ctx!.storage.delete(a[0] as number);
                        break;
                    default:
                        throw new Error('Unknown GL operation ' + code);
                }
            }
            if (sync) {
                this.reader.complete(at, result);
            }
        } catch (error) {
            if (sync) {
                this.reader.complete(at, error, true);
            } else {
                throw new Error((op?.name ?? 'GL drawable') + ': ' + String(error));
            }
        }
        return false;
    };

    /** Replays both JOGL and jaggl into the worker's existing WebGpuGL implementation. */
    constructor(readonly ring: RenderRing, reply: SharedArrayBuffer, private readonly createDrawable: (surface: WorkerGlCanvas, caps: GLCapabilities) => Drawable) {
        this.reader = new GlCommandReader(ring, reply);
    }

    /** Creates the remote surface before allowing the page to expose the GL drawable to Java. */
    attach(message: Extract<GlMessage, { t: RenderCommand.Attach }>): boolean {
        const display = transferredGlSurface(message.canvas, message.sizes);
        try {
            if (!display.surface.getContext('webgpu')) {
                return false;
            }
            const [samples, alpha, doubleBuffered] = message.params;
            const caps = new GLCapabilities();
            caps.setSampleBuffers(samples >= 2);
            caps.setNumSamples(samples);
            caps.setAlphaBits(alpha);
            caps.setDoubleBuffered(!!doubleBuffered);
            const drawable = this.createDrawable(display.surface, caps);
            this.displays.set(message.id, Object.assign(display, { drawable }));
            return true;
        } finally {
            if (!this.displays.has(message.id)) {
                display.surface.dispose();
            }
        }
    }
}

/** Embedded render-worker entry point for the JOGL and jaggl WebGPU contexts. */
export async function runGlWorker(start: RenderStart): Promise<void> {
    let replay: GlReplay;
    try {
        const gpu = await ensureWebGpuDevice();
        if (!gpu || typeof Atomics.waitAsync !== 'function') throw new Error('Worker WebGPU unavailable');
        prepareWorkerReadback(gpu);
        const factory = new WebGpuDrawableFactory(webGpuCapsProfile(gpu.device.limits), { device: gpu, resolveSurface: target => canvasSurface(target, true) });
        replay = new GlReplay(new RenderRing(start.commands), start.reply, (canvas, caps) => factory.getGLDrawable(canvas, caps, null) as Drawable);
    } catch {
        self.postMessage(false);
        return;
    }
    self.onmessage = (event: MessageEvent<GlMessage>) => {
        const m = event.data;
        if (m.t === RenderCommand.Reply) {
            replay.reader.reply = m.buffer;
            Atomics.store(m.ack, 0, 1);
        } else {
            let result = -1;
            try { if (replay.attach(m)) result = 1; }
            catch (error) { console.warn('OpenGL worker surface unavailable', error); }
            finally { Atomics.store(m.ack, 0, result); }
        }
    };
    self.postMessage(true);
    void replay.ring.run(replay.consume);
}

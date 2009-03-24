// Copied by rs-lazarus from its std/src/gpu/gl/render-client.ts into the RuneScape 2 (rev 540)
// client (built 2009-03-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type BrowserGlCanvas from '../BrowserGlCanvas';
import { GLX as E } from '../GlEnums';
import { GLContext, type GL, type GLDrawable, type GLCapabilities } from '../GlTypes';
import { toJoglView } from '../GraphicsDriver';
import WebGpuGL from '../WebGpuGL';
import { GlControl, glOps, type OpenGlDriver } from './render-abi';
import { GlClientArrays, usesClientArrays } from './client-arrays';
import { GlCommandWriter } from './render-codec';
import { RenderBackend, RenderCommand, connectRenderer, growRenderReply, renderWorkerAvailable, type RenderConnection } from '../worker/connection';
// The decompiler follows type imports when vendoring the runtime worker's entry point.
export type { GlReplay } from './render-worker';

type OverlayFor = (target: object) => BrowserGlCanvas | null;

// Any of these may change the top modelview matrix, including transforms replayed by a display list.
const modelviewChanges = new Set(['glLoadIdentity', 'glLoadMatrixf', 'glMultMatrixf', 'glOrtho',
    'glPopMatrix', 'glRotatef', 'glScalef', 'glTranslatef', 'glCallList']);

/** glGenBuffersARB(I[II)V. WebGpuGL hands out consecutive names per context and creates storage at bind time. */
function queuedBufferNames(code: number, context: number, writer: GlCommandWriter): OpenGlDriver['glGenBuffersARB'] {
    const first = new Int32Array(1);
    let next: number | undefined;
    return function (count, names, offset) {
        if (count !== 1 || !(names instanceof Int32Array) || !Number.isInteger(offset) || offset < 0 || offset >= names.length) {
            // The native handles bulk calls and Java array failures. Even a failed store can consume a name.
            next = undefined;
            writer.call(code, context, arguments, true);
            return;
        }
        if (next === undefined) {
            writer.call(code, context, [1, first, 0], true);
            next = first[0];
        } else {
            // Replay advances the same allocator before the client's subsequent bind or query.
            writer.call(GlControl.GenSingleBuffer, context, []);
        }
        names[offset] = next;
        next = (next + 1) | 0;
    };
}

/** Builds the page's GL dispatch table once per context. Only implemented driver entry points are exposed. */
export function queuedGlDriver(context: number, writer: GlCommandWriter, syncSize?: () => void): OpenGlDriver {
    const driver = Object.create(null);
    const arrays = new GlClientArrays(context, writer);
    const uniforms = new Map<bigint, Map<string, number>>();
    const modelview = new Float32Array(16);
    let modelviewKnown = false;
    for (const op of glOps) {
        if (typeof (WebGpuGL.prototype as unknown as Record<string, unknown>)[op.name] !== 'function') continue;
        const byteArg = op.name === 'glBufferDataARBBytes' ? 2 : op.name === 'glBufferSubDataARBBytes' ? 3 : 0;
        if (op.name === 'glGenBuffersARB') {
            driver[op.name] = queuedBufferNames(op.code, context, writer);
        } else if (op.name === 'glCreateProgramObjectARB') {
            driver[op.name] = function () {
                const program = writer.call(op.code, context, arguments, true) as bigint;
                if (program !== 0n) {
                    uniforms.set(program, new Map());
                }
                return program;
            };
        } else if (op.name === 'glGetUniformLocationARB') {
            driver[op.name] = function (program: bigint, name: string) {
                const locations = uniforms.get(program);
                const cached = locations?.get(name);
                if (cached !== undefined) {
                    writer.ring.check();
                    return cached;
                }
                const location = writer.call(op.code, context, arguments, true) as number;
                // A negative result can also signal GL_INVALID_OPERATION on an unlinked program.
                if (location >= 0) {
                    locations?.set(name, location);
                }
                return location;
            };
        } else if (op.name === 'glLinkProgramARB' || op.name === 'glDeleteObjectARB') {
            driver[op.name] = function (handle: bigint) {
                writer.call(op.code, context, arguments);
                // A deleted current program can still answer queries until unbound. Leave those to replay.
                if (op.name === 'glLinkProgramARB') {
                    uniforms.get(handle)?.clear();
                } else {
                    uniforms.delete(handle);
                }
            };
        } else if (op.name === 'glGetFloatv') {
            driver[op.name] = function (pname: number, dest: unknown, offset: number) {
                if (pname !== E.GL_MODELVIEW_MATRIX || !(dest instanceof Float32Array) ||
                    !Number.isInteger(offset) || offset < 0 || offset + 16 > dest.length) {
                    return writer.call(op.code, context, arguments, true);
                }
                if (!modelviewKnown) {
                    writer.call(op.code, context, [pname, modelview, 0], true);
                    modelviewKnown = true;
                } else {
                    writer.ring.check();
                }
                dest.set(modelview, offset);
            };
        } else if (modelviewChanges.has(op.name)) {
            driver[op.name] = function () {
                modelviewKnown = false;
                return writer.call(op.code, context, arguments);
            };
        } else if (op.name === 'glProgramLocalParameter4fvARB') {
            driver[op.name] = function () {
                const params = arguments[2], offset = arguments[3];
                // The float[] overload reads exactly four values starting at params_offset.
                if (params instanceof Float32Array && params.length > 4 && Number.isInteger(offset) && offset >= 0 && offset + 4 <= params.length) {
                    arguments[2] = params.subarray(offset, offset + 4);
                    arguments[3] = 0;
                }
                return writer.call(op.code, context, arguments);
            };
        } else if (byteArg || op.name === 'glBindBufferARB' || op.name === 'glDeleteBuffersARB' ||
            op.name === 'glBufferDataARB' || op.name === 'glBufferSubDataARB') {
            driver[op.name] = function () {
                if (byteArg) {
                    // jaggl's scratch heap may be much larger than the upload.
                    const bytes = arguments[byteArg], size = arguments[byteArg - 1], offset = arguments[byteArg + 1];
                    if (bytes && size >= 0 && offset >= 0 && offset + size <= bytes.length && (offset || size !== bytes.length)) {
                        arguments[byteArg] = bytes.subarray(offset, offset + size);
                        arguments[byteArg + 1] = 0;
                    }
                } else if (op.name === 'glDeleteBuffersARB' && arguments[1]?.buffer instanceof SharedArrayBuffer) {
                    // The page and replay must observe the same names even when the caller shares its array.
                    arguments[1] = arguments[1].slice();
                }
                writer.call(op.code, context, arguments);
                arrays.bufferCall(op.name, arguments);
            };
        } else if (syncSize && (op.name === 'glViewport' || op.name.startsWith('glReadPixels'))) {
            driver[op.name] = function () {
                syncSize();
                return writer.call(op.code, context, arguments, op.sync);
            };
        } else driver[op.name] = usesClientArrays(op.name) ? function () {
            arrays.before(op.name, arguments);
            return writer.call(op.code, context, arguments);
        } : function () { return writer.call(op.code, context, arguments, op.sync); };
    }
    return driver;
}

class RemoteContext extends GLContext {
    private destroyed = false;
    private readonly gl: OpenGlDriver;

    /** JOGL creates one driver per GLContext. Its commands always identify that context in the worker. */
    constructor(private readonly drawable: RemoteDrawable, private readonly id: number) {
        super();
        this.gl = queuedGlDriver(id, drawable.renderer.writer, drawable.syncSize);
    }

    /** javax.media.opengl.GLContext.makeCurrent()I, including the first-current and unrealized results. */
    makeCurrent(): number {
        this.drawable.syncSize();
        const old = GLContext.getCurrent();
        if (old === this) {
            return GLContext.CONTEXT_CURRENT;
        }
        old?.release();
        if (this.destroyed || !this.drawable.realized) {
            return GLContext.CONTEXT_NOT_CURRENT;
        }
        const result = this.drawable.renderer.writer.call(GlControl.MakeCurrent, this.id, [], true) as number;
        if (result !== GLContext.CONTEXT_NOT_CURRENT) {
            RemoteContext.setCurrent(this);
        }
        return result;
    }

    /** javax.media.opengl.GLContext.release()V. */
    release(): void {
        if (!this.destroyed) {
            this.drawable.renderer.writer.call(GlControl.Release, this.id, []);
        }
        RemoteContext.setCurrent(null);
    }

    /** javax.media.opengl.GLContext.destroy()V, releasing this driver's resources exactly once. */
    destroy(): void {
        if (this.destroyed) {
            return;
        }
        this.destroyed = true;
        this.drawable.renderer.writer.call(GlControl.Destroy, this.id, []);
        this.drawable.dropContext();
    }

    private jogl: GL | null = null;

    /** javax.media.opengl.GLContext.getGL()Ljavax/media/opengl/GL;. */
    getGL(): GL {
        return (this.jogl ??= toJoglView(this.gl));
    }

    /** Host only: the bigint-handle OpenGlDriver used by jaggl. */
    driver(): OpenGlDriver {
        return this.gl;
    }
}

export class RemoteDrawable implements GLDrawable {
    realized = false;
    private contexts = 0;
    private id = 0;
    private overlay: BrowserGlCanvas | null = null;
    /** A same-task AWT canvas resize must enter the FIFO before a new viewport, readback or swap. */
    readonly syncSize = (): void => {
        this.overlay?.getWidth();
    };

    /** A page-side GLDrawable owns the DOM overlay while its contexts and targets live in the worker. */
    constructor(readonly renderer: GlRenderer, private readonly target: object, private readonly caps: GLCapabilities, private readonly overlayFor: OverlayFor) {
    }

    /** Transfers a fresh overlay and verifies the worker can acquire its WebGPU canvas context. */
    attach(): boolean {
        if (this.id) {
            return true;
        }
        const overlay = this.overlayFor(this.target);
        if (!overlay) {
            return false;
        }
        const id = this.renderer.allocate();
        const sizes = new Int32Array(4);
        try {
            const canvas = overlay.transfer((w, h, bw, bh) => {
                if (sizes[0] === w && sizes[1] === h && sizes[2] === bw && sizes[3] === bh) {
                    return;
                }
                sizes.set([w, h, bw, bh]);
                if (this.id === id) {
                    this.renderer.writer.resize(id, w, h, bw, bh);
                }
            });
            const params = Int32Array.of(this.caps.getSampleBuffers() ? this.caps.getNumSamples() : 0, this.caps.getAlphaBits(), Number(this.caps.getDoubleBuffered()));
            const ack = new Int32Array(new SharedArrayBuffer(4));
            this.renderer.worker.postMessage({ t: RenderCommand.Attach, canvas, id, sizes, params, ack }, [canvas]);
            this.renderer.writer.ring.waitFor(() => Atomics.load(ack, 0) !== 0);
            if (Atomics.load(ack, 0) !== 1) {
                return false;
            }
            overlay.identifyWorker(RenderBackend.OpenGL, this.renderer.writer.ring);
            this.overlay = overlay;
            this.id = id;
            overlay.setVisible(this.realized);
            return true;
        } finally {
            if (!this.id) {
                overlay.dispose();
            }
        }
    }

    /** javax.media.opengl.GLDrawable.createContext, also used by jaggl's init and prepareSurface. */
    createContext(_share: GLContext | null): RemoteContext {
        if (!this.attach()) {
            throw new Error('Unable to create OpenGL worker drawable');
        }
        const context = this.renderer.allocate();
        this.renderer.writer.call(GlControl.CreateContext, this.id, [context]);
        this.contexts++;
        return new RemoteContext(this, context);
    }

    /** javax.media.opengl.GLDrawable.setRealized(Z)V. The overlay remains available for a later re-realization. */
    setRealized(value: boolean): void {
        if (value && !this.attach()) {
            return;
        }
        this.realized = value;
        this.overlay?.setVisible(value);
        if (this.id) {
            this.renderer.writer.call(GlControl.Realize, this.id, [value]);
        }
        this.dropUnused();
    }

    /** GLDrawable.swapBuffers()V, shared by both jaggl swapBuffers JNI descriptors. */
    swapBuffers(): void {
        this.syncSize();
        if (this.id) {
            this.renderer.writer.call(GlControl.Present, this.id, []);
        }
    }

    /** GLDrawable world-draw brackets keep the window size fixed while a scene submits its primitives. */
    beginWorldDraw(): void {
        if (this.id) {
            this.renderer.writer.call(GlControl.BeginWorld, this.id, []);
        }
    }

    /** Ends the bracket opened by beginWorldDraw. */
    endWorldDraw(): void {
        if (this.id) {
            this.renderer.writer.call(GlControl.EndWorld, this.id, []);
        }
    }

    /** A destroyed GLContext relinquishes its reference to the transferred drawable. */
    dropContext(): void {
        this.contexts--;
        this.dropUnused();
    }

    /** Releases both ends of the overlay after the last context leaves an unrealized drawable. */
    private dropUnused(): void {
        if (this.realized || this.contexts || !this.id) {
            return;
        }
        this.renderer.writer.call(GlControl.DropDrawable, this.id, []);
        this.renderer.writer.flush();
        this.id = 0;
        this.overlay?.dispose();
        this.overlay = null;
    }
}

class GlRenderer {
    readonly writer: GlCommandWriter;
    readonly worker: Worker;
    private next = 1;

    /** One dedicated GL worker serves every drawable and context opened by this applet. */
    constructor({ worker, ring, reply }: RenderConnection) {
        this.worker = worker;
        this.writer = new GlCommandWriter(ring, bytes => reply = growRenderReply(worker, ring, reply, bytes));
    }

    /** Allocates unique drawable and context names in this connection's FIFO. */
    allocate(): number {
        return this.next++;
    }
}

let active: GlRenderer | null = null;
let connecting: Promise<void> | undefined;

/** Acquires the worker WebGPU device at JOGL boot or when Java loads jaggl, before context creation becomes synchronous. */
export function prepareGlRenderer(): Promise<void> {
    if (!renderWorkerAvailable(RenderBackend.OpenGL)) return Promise.resolve();
    return connecting ??= connectRenderer(RenderBackend.OpenGL).then(connection => { if (connection) active = new GlRenderer(connection); });
}

/** Returns a transferable JOGL/jaggl drawable, or allows the existing local factory to handle the target. */
export function workerGlDrawable(target: object, caps: GLCapabilities, overlay: OverlayFor): RemoteDrawable | null {
    if (!active) return null;
    const drawable = new RemoteDrawable(active, target, caps, overlay);
    try { if (drawable.attach()) return drawable; }
    catch (error) { console.warn('Could not attach OpenGL worker drawable', error); }
    return null;
}

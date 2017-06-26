// Copied by rs-lazarus from its std/src/gpu/dx/render-worker.ts into the RuneScape 3 (rev 882)
// client (built 2017-06-26), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderCommand, type RenderStart } from '../worker/connection';
import { ensureWebGpuDevice, GpuDevice } from '..';
import { prepareWorkerReadback } from '../PixelReadback';
import { transferredGlSurface } from '../WorkerGlCanvas';
import { registerJniClass } from '../../jvm/jni';
import * as memory from '../../natives/memory';
import { createPeer, free, peerObject, release } from '../../natives/peers';
import { jagdxBindings, jagdxNative } from '../../natives/jagdx/bindings';
import type Direct3DDevice from '../../natives/jagdx/Direct3DDevice';
import { deviceContextSignature, FORGET_HANDLE, PAYLOAD_CHUNK, peerDeclarationOp, peerLightOp, renderOps, RESIZE, type RenderOp } from './render-abi';
import { unpackLight, unpackVertexElements, type RenderMessage } from './render-protocol';
import { Control, RenderRing } from './render-ring';
import { D3D_OK, D3DERR_DEVICELOST, DeclarationResource, LightStruct, type GeometryResource, type SwapChainResource } from '../../natives/jagdx/resources';

/** The Java fields read by the existing Direct3D bindings when invoked in this worker. */
class PresentParameters {
    readonly BackBufferWidth: number;
    readonly BackBufferHeight: number;
    readonly BackBufferFormat: number;
    readonly MultiSampleType: number;

    /** Reconstitutes the applet's D3DPRESENT_PARAMETERS snapshot for the worker JNI table. */
    constructor(values: Int32Array) {
        [this.BackBufferWidth, this.BackBufferHeight, this.BackBufferFormat, this.MultiSampleType] = values;
    }
}
registerJniClass(PresentParameters, 'jagdx/D3DPRESENT_PARAMETERS', { fields: {
    'BackBufferWidth:I': 'BackBufferWidth', 'BackBufferHeight:I': 'BackBufferHeight',
    'BackBufferFormat:I': 'BackBufferFormat', 'MultiSampleType:I': 'MultiSampleType',
} });

export class RenderReplay {
    private readonly handles = new Map<number, bigint>();
    private readonly displays = new Map<number, ReturnType<typeof transferredGlSurface>>();
    private readonly natives = renderOps.map(op => jagdxNative(op.owner, op.name, op.descriptor));
    private readonly arguments = renderOps.map(op => new Array(op.fields.length + 1).fill(null));
    private readonly inlineCalls: Array<((start: number, size: number) => void) | undefined>;
    private scratch = 0n;
    private scratchSize = 0;
    private chunks: Uint8Array | null = null;
    private readonly light = new LightStruct();
    private lost = false;
    /** Dispatches a record from the shared FIFO and identifies Present as a canvas task boundary. */
    readonly consume = (code: number, at: number): boolean => {
        if (this.lost) {
            return this.skip(code);
        }
        const words = this.ring.words, id = words[at + 2];
        if (code === PAYLOAD_CHUNK) {
            this.chunks = this.ring.readChunk(at, this.chunks);
        } else if (code === FORGET_HANDLE) {
            this.handles.delete(id);
            this.displays.get(id)?.surface.dispose();
            this.displays.delete(id);
        } else if (code === RESIZE) {
            const display = this.displays.get(id);
            if (display) {
                display.width = words[at + 3];
                display.height = words[at + 4];
                display.glBackingWidth = words[at + 5];
                display.glBackingHeight = words[at + 6];
            }
        } else {
            const op = renderOps[code - 4];
            try {
                this.invoke(op, at);
            } catch (error) {
                throw new Error(op.owner + '.' + op.name + ': ' + String(error));
            }
            return op.name === 'Present';
        }
        return false;
    };

    /** Replays the page's jagdx calls against this worker's own native heap, COM peers and WebGPU device. */
    constructor(readonly ring: RenderRing, public reply: SharedArrayBuffer) {
        this.inlineCalls = renderOps.map(op => this.inlineCall(op));
        // Observe loss even when the FIFO is idle. The worker owns a single GPU for its lifetime.
        GpuDevice.current()?.device.lost.then(info => this.deviceLost(info.message), () => {});
    }

    /** No Reset can restore these peers. Skipped releases and target changes would otherwise pin them. */
    private deviceLost(message: string): void {
        this.lost = true;
        Atomics.store(this.ring.control, Control.Lost, 1);
        console.warn('[jagdx] WebGPU device lost: ' + message);
        for (const handle of this.handles.values()) {
            // A peer can have several aliases or outstanding caller and device references.
            try {
                free(handle);
            } catch (error) {
                console.warn('[jagdx] failed to dispose a lost device resource', error);
            }
        }
        this.handles.clear();
        for (const display of this.displays.values()) {
            display.surface.dispose();
        }
        this.displays.clear();
        this.chunks = null;
        if (this.scratch) {
            memory.free(this.scratch);
            this.scratch = 0n;
            this.scratchSize = 0;
        }
    }

    /** Keep draining the FIFO to complete frame fences and synchronous readbacks queued before loss. */
    private skip(code: number): boolean {
        const op = renderOps[code - 4];
        if (op?.download) {
            Atomics.store(this.ring.control, Control.Result, D3DERR_DEVICELOST);
            Atomics.store(this.ring.control, Control.ReplyDone, 1);
        }
        return op?.name === 'Present';
    }

    /** Decode common IDirect3DDevice9 binding, state and draw signatures directly from the FIFO. */
    private inlineCall(op: RenderOp): ((start: number, size: number) => void) | undefined {
        if (op.owner !== 'jagdx/IDirect3DDevice' || op === peerLightOp || !op.descriptor.endsWith(')I')) {
            return undefined;
        }
        const call = this.natives[op.code - 4];
        const words = this.ring.words;
        const handle = (at: number): bigint => this.handles.get(words[at]) ?? 0n;
        switch (op.fields.join('')) {
            case 'JJ':
                return at => call(null, handle(at), handle(at + 1));
            case 'JIJ':
                return at => call(null, handle(at), words[at + 1], handle(at + 2));
            case 'JIJII':
                return at => call(null, handle(at), words[at + 1], handle(at + 2), words[at + 3], words[at + 4]);
            case 'JI[FI': {
                // Both shader constant setters consume these aligned inline floats before advancing the FIFO.
                const bytes = this.ring.bytes;
                return (at, size) => {
                    const values = new Float32Array(bytes.buffer, bytes.byteOffset + (at + 4) * 4, size / 4);
                    call(null, handle(at), words[at + 1], values, words[at + 3]);
                };
            }
            case 'JII':
                return at => call(null, handle(at), words[at + 1], words[at + 2]);
            case 'JIII':
                return at => call(null, handle(at), words[at + 1], words[at + 2], words[at + 3]);
            case 'JIIII':
                return at => call(null, handle(at), words[at + 1], words[at + 2], words[at + 3], words[at + 4]);
            case 'JIIIIII':
                return at => call(null, handle(at), words[at + 1], words[at + 2], words[at + 3], words[at + 4], words[at + 5], words[at + 6]);
        }
    }

    /** IDirect3D9::CreateDevice on the transferred drawable. Only a successfully realized device is exposed. */
    attach(message: Extract<RenderMessage, { t: RenderCommand.Attach }>): boolean {
        if (this.lost) return false;
        const display = transferredGlSurface(message.canvas, message.sizes);
        const { surface } = display;
        try {
            if (!surface.getContext('webgpu')) {
                return false;
            }
            const create = jagdxBindings['jagdx/IDirect3D'].natives[deviceContextSignature];
            const device = create(null, 0n, 0, 0, surface, 0, message.params && new PresentParameters(message.params)) as bigint;
            if (!device) {
                return false;
            }
            this.handles.set(message.id, device);
            this.windowSurfaces(device, message.id + 1);
            this.displays.set(message.id, display);
            return true;
        } finally {
            if (!this.displays.has(message.id)) {
                surface.dispose();
            }
        }
    }

    /** Names the new implicit color/depth surfaces after CreateDevice or Reset without taking a caller reference. */
    private windowSurfaces(device: bigint, first: number): void {
        const d = peerObject<Direct3DDevice>(device)!;
        for (const depth of [false, true]) {
            const h = d.windowSurface(depth);
            this.handles.set(first + Number(depth), h);
            release(h);
        }
    }

    /** A worker-local direct buffer for pointer-based JNI arguments. Its address never crosses threads. */
    private transferAddress(size: number, payload?: Uint8Array): bigint {
        if (!this.scratch || size > this.scratchSize) {
            if (this.scratch) {
                memory.free(this.scratch);
            }
            this.scratchSize = Math.max(4096, size);
            this.scratch = memory.allocate(this.scratchSize);
        }
        if (payload) {
            memory.view(this.scratch, size).set(payload);
        }
        return this.scratch;
    }

    /** Resolves command handles and recreates typed arrays or pointers using the bytes copied at issue time. */
    private invoke(op: RenderOp, at: number): void {
        const ring = this.ring, words = ring.words;
        const id = words[at + 2], size = words[at + 3], start = at + 4;
        const inline = this.inlineCalls[op.code - 4];
        if (inline !== undefined && !id && this.chunks === null) {
            inline(start, size);
            return;
        }
        const args = this.arguments[op.code - 4];
        let payload: Uint8Array | undefined;
        if (size && !op.download) {
            const offset = (start + op.fields.length) * 4;
            payload = this.chunks ?? ring.bytes.subarray(offset, offset + size);
        }
        this.chunks = null;
        if (op.geometryUpload) {
            // IDirect3D{Vertex,Index}Buffer.Upload consumes the inline or reassembled bytes before the FIFO advances.
            const buffer = peerObject<GeometryResource>(this.handles.get(words[start])!);
            if (buffer && payload) {
                buffer.device.updateBufferBytes(buffer, words[start + 1], payload);
            }
            return;
        }
        if (op === peerDeclarationOp) {
            this.handles.set(id, createPeer(new DeclarationResource(unpackVertexElements(payload))));
            return;
        }
        if (op === peerLightOp) {
            const device = peerObject<Direct3DDevice>(this.handles.get(words[start])!)!;
            unpackLight(this.light, words[start + 2], payload!);
            device.setLight(words[start + 1], this.light);
            return;
        }
        for (let i = 0; i < op.fields.length; i++) {
            const slot = start + i;
            switch (op.fields[i]) {
                case 'J':
                    args[i + 1] = this.handles.get(words[slot]) ?? 0n;
                    break;
                case 'F':
                    args[i + 1] = ring.floats[slot];
                    break;
                case 'Z':
                    args[i + 1] = words[slot] !== 0;
                    break;
                case 'I':
                    args[i + 1] = words[slot];
                    break;
                case 'A':
                    args[i + 1] = this.transferAddress(size, payload);
                    break;
                case '[B':
                    args[i + 1] = payload && new Int8Array(payload.buffer, payload.byteOffset, size);
                    break;
                case '[F':
                    args[i + 1] = payload ? new Float32Array(payload.buffer, payload.byteOffset, size / 4) : new Float32Array(0);
                    break;
                default:
                    args[i + 1] = payload ? new PresentParameters(new Int32Array(payload.buffer, payload.byteOffset, size / 4)) : null;
            }
        }
        const value = Reflect.apply(this.natives[op.code - 4], null, args);
        if (op.download) {
            if (value === D3D_OK) {
                new Uint8Array(this.reply, 0, size).set(memory.view(this.scratch, size));
            }
            Atomics.store(ring.control, Control.Result, Number(value));
            Atomics.store(ring.control, Control.ReplyDone, 1);
        } else if (op.name === 'Reset') {
            this.windowSurfaces(args[1], id);
        } else if (id) {
            if (!value) {
                throw new Error('Could not create or reference ' + op.owner + '.' + op.name);
            }
            this.handles.set(id, value as bigint);
            if (op.name === 'CreateAdditionalSwapChain') {
                const back = peerObject<SwapChainResource>(value as bigint)!.getBackBuffer();
                this.handles.set(id + 1, back);
                release(back);
            }
        }
        // Bytecode and matrices can reference an entire multi-record upload. Drop that view after the native returns.
        if (payload) {
            args.fill(null);
        }
    }

    /** Runs the shared graphics FIFO until the worker fails or is terminated. */
    run(): Promise<void> {
        return this.ring.run(this.consume);
    }
}

/** Entry point bundled as LAZARUS_RENDER_WORKER, running outside the page's JVM. */
export async function runRenderWorker(start: RenderStart): Promise<void> {
    let replay: RenderReplay;
    try {
        const gpu = await ensureWebGpuDevice();
        if (!gpu || typeof Atomics.waitAsync !== 'function') throw new Error('Worker WebGPU unavailable');
        prepareWorkerReadback(gpu);
        replay = new RenderReplay(new RenderRing(start.commands), start.reply);
    } catch {
        self.postMessage(false);
        return;
    }
    self.onmessage = (event: MessageEvent<RenderMessage>) => {
        const message = event.data;
        if (message.t === RenderCommand.Reply) {
            replay.reply = message.buffer;
            Atomics.store(message.ack, 0, 1);
        } else {
            let result = -1;
            try {
                if (replay.attach(message)) result = 1;
            } catch (error) {
                console.warn('[jagdx] could not realize the worker drawable', error);
            } finally {
                Atomics.store(message.ack, 0, result);
            }
        }
    };
    self.postMessage(true);
    void replay.run();
}

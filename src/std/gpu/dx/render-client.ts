// Copied by rs-lazarus from its std/src/gpu/dx/render-client.ts into the RuneScape 3 (rev 793)
// client (built 2014-01-22), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ShaderStage } from '../TranslatedProgram';
import { RenderBackend, RenderCommand, growRenderReply } from '../worker/connection';
import { renderWorkerOverlay, type BrowserGlCanvas } from '..';
import { DIRECT3D_PIXEL_CONSTANTS, DIRECT3D_VERTEX_CONSTANTS } from './Direct3DShader';
import type { ScriptClass, ScriptNative } from '../../jvm/jni';
import * as memory from '../../natives/memory';
import { peerObject } from '../../natives/peers';
import { jagdxBindings, jagdxNative } from '../../natives/jagdx/bindings';
import { createShader, declarationElements } from '../../natives/jagdx/IDirect3DDevice';
import { installPeerBindings } from './peer-bindings';
import { deviceContextSignature, peerDeclarationOp, peerLightOp, renderOps, type RenderOp } from './render-abi';
import { packLight, packVertexElements, presentParameters, returnBackBufferSize, type RenderMessage } from './render-protocol';
import { Control, RenderWriter } from './render-ring';
import {
    TextureKind,
    D3D_OK, D3DERR_DEVICELOST, D3DERR_DEVICENOTRESET, D3DERR_INVALIDCALL, D3DLOCK_DISCARD, D3DLOCK_READONLY, D3DUSAGE_DYNAMIC, E_FAIL, textureDescription, textureFormat,
    lockTextureRegion, renderTargetFormat, surfaceRectFits, textureTransferBytes, unlockTextureRegion, updateTextureLevel,
    GeometryWrites, type LightStruct, type Lock, type LockBufferStruct, SurfaceKind, type TextureDescription, type TextureLock, type VertexElement,
} from '../../natives/jagdx/resources';

const FIRST_HANDLE = 0x40000000n;
type Args = ArrayLike<any>; // Same order as ScriptNative, including the declaring class in slot zero.

const enum ResourceKind {
    Device,
    Buffer,
    Surface,
    Texture,
    Chain,
    Object,
}

interface Device {
    kind: ResourceKind.Device;
    overlay: BrowserGlCanvas;
    back: bigint;
    windowDepth: bigint;
    color: bigint;
    depth: bigint;
    indices: bigint;
    samples: number;
}
interface BufferMirror {
    kind: ResourceKind.Buffer;
    device: bigint;
    size: number;
    dynamic: boolean;
    shadow: bigint;
    lock: Lock | null;
    upload: RenderOp;
    writes: GeometryWrites;
}
interface Surface {
    kind: ResourceKind.Surface;
    device: bigint;
    surfaceKind: SurfaceKind;
    width: number;
    height: number;
    format: number;
    parent: bigint;
    level: number;
    samples: number;
}
type Resource = Device | BufferMirror | Surface | { kind: ResourceKind.Texture; device: bigint; desc: TextureDescription; locks?: Map<number, TextureLock> }
    | { kind: ResourceKind.Chain; device: bigint; additional: bigint } | { kind: ResourceKind.Object };
type Entry = Resource & { refs: number };

/** The synchronous Java side of jagdx. Both COM bindings submit to the same worker device and resource table. */
export class RenderClient {
    private nextHandle = FIRST_HANDLE;
    private readonly resources = new Map<bigint, Entry>();
    private readonly uploads = new Map(renderOps.filter(op => op.name === 'Upload').map(op => [op.owner, op]));
    private readonly light = new Float32Array(25);
    private readonly lightBytes = new Uint8Array(this.light.buffer);
    private enabled = true;

    /** Owns the page handles, synchronous COM mirrors and shared link for one applet. */
    constructor(private readonly worker: Worker, readonly writer: RenderWriter, private reply: SharedArrayBuffer) {
    }

    /** Links static handles and jaclib instance peers to the worker that owns their device. */
    bindings(): Record<string, ScriptClass> {
        const classes: Record<string, ScriptClass> = {};
        for (const [owner, binding] of Object.entries(jagdxBindings)) {
            const natives = { ...binding.natives };
            classes[owner] = { natives, resolve: binding.resolve };
            for (const op of renderOps) {
                if (op.owner !== owner || op === peerDeclarationOp || op === peerLightOp) {
                    continue;
                }
                const original = jagdxNative(owner, op.name, op.descriptor);
                const client = this;
                const remote = this.link(op);
                natives[op.name + op.descriptor] = function(_cls, handle) {
                    if (owner === 'jagdx/D3DLIGHT' && client.enabled) {
                        const value = Reflect.apply(original, null, arguments);
                        client.writer.send(op, op.name === 'Create' ? Number(value) : 0, arguments);
                        if (op.name === 'Destroy') {
                            client.writer.forget(Number(handle));
                        }
                        return value;
                    }
                    if (handle >= FIRST_HANDLE) {
                        return remote(arguments);
                    }
                    return Reflect.apply(original, null, arguments);
                };
            }
        }
        const adapter = classes['jagdx/IDirect3D'].natives as Record<string, ScriptNative>;
        const localCreate = adapter[deviceContextSignature];
        adapter[deviceContextSignature] = (cls, adapter, index, type, canvas, flags, params) =>
            this.createDevice(canvas, params) || localCreate(cls, adapter, index, type, canvas, flags, params);
        installPeerBindings(classes, this);
        return classes;
    }

    /** Assigns an opaque Java long in a range disjoint from the page's jaclib peers. */
    private reserve(resource: Resource, refs = 1): bigint {
        if (this.nextHandle > 0x7fffffffn) {
            throw new Error('jagdx render handles exhausted');
        }
        const id = this.nextHandle++;
        this.resources.set(id, Object.assign(resource, { refs }));
        return id;
    }

    /** IDirect3DDevice9 owns its implicit swap chain and holds another reference to each bound surface. */
    private windowSurfaces(device: bigint, d: Device, width: number, height: number): void {
        const surface = (surfaceKind: SurfaceKind) => this.reserve({ kind: ResourceKind.Surface, surfaceKind, device, width, height, format: 21, parent: 0n, level: 0, samples: d.samples }, 2);
        d.color = d.back = surface(SurfaceKind.Window);
        d.depth = d.windowDepth = surface(SurfaceKind.Depth);
        d.indices = 0n;
    }

    /** IDirect3D9::CreateDevice transfers a fresh overlay. Failure before exposing a handle allows local creation on a fresh canvas. */
    createDevice(canvas: object | null, params: object | null): bigint {
        if (!this.enabled || !canvas || this.lost) {
            return 0n;
        }
        const overlay = renderWorkerOverlay(canvas);
        if (!overlay) {
            return 0n;
        }
        const d: Device = { kind: ResourceKind.Device, overlay, back: 0n, windowDepth: 0n, color: 0n, depth: 0n, indices: 0n, samples: 1 };
        const id = this.reserve(d);
        const sizes = new Int32Array(4);
        let attached = false;
        try {
            if (!overlay.isDisplayable() || overlay.getWidth() <= 0 || overlay.getHeight() <= 0) {
                return 0n;
            }
            const offscreen = overlay.transfer((w, h, bw, bh) => {
                if (sizes[0] === w && sizes[1] === h && sizes[2] === bw && sizes[3] === bh) {
                    return;
                }
                sizes.set([w, h, bw, bh]);
                if (attached) {
                    this.writer.resize(Number(id), w, h, bw, bh);
                }
            });
            const values = presentParameters(params, sizes[0], sizes[1]);
            d.samples = values && values[3] >= 2 ? 4 : 1;
            const ack = new Int32Array(new SharedArrayBuffer(4));
            const message: RenderMessage = { t: RenderCommand.Attach, id: Number(id), canvas: offscreen, sizes, params: values, ack };
            this.worker.postMessage(message, [offscreen]);
            this.writer.ring.waitFor(() => Atomics.load(ack, 0) !== 0);
            if (Atomics.load(ack, 0) < 0) {
                return 0n;
            }
            this.windowSurfaces(id, d, sizes[0], sizes[1]);
            returnBackBufferSize(params, values);
            overlay.identifyWorker(RenderBackend.DirectX, this.writer.ring);
            attached = true;
            return id;
        } catch (error) {
            console.warn('[jagdx] render worker could not attach the canvas', error);
            // A startup timeout may leave a device in flight. Retire the worker if no other device is using it.
            if (![...this.resources.values()].some(entry => entry !== d && entry.kind === ResourceKind.Device)) {
                this.enabled = false;
                this.worker.terminate();
            }
            return 0n;
        } finally {
            if (!attached) {
                this.resources.delete(id);
                overlay.dispose();
            }
        }
    }

    /** This worker's WebGPU device is permanently unavailable. See Direct3DDevice.lost. */
    private get lost(): boolean {
        return Atomics.load(this.writer.ring.control, Control.Lost) !== 0;
    }

    /** Mirrors the references taken by IUnknown, GetSurfaceLevel and the device's bound targets. */
    private retain(h: bigint): number {
        const entry = this.resources.get(h);
        return entry ? ++entry.refs : 0;
    }

    /** Frees the shadow allocation and aliases when the corresponding explicit or implicit COM reference reaches zero. */
    private drop(h: bigint): number {
        const r = this.resources.get(h);
        if (!r) {
            return 0;
        }
        if (--r.refs) {
            return r.refs;
        }
        this.resources.delete(h);
        this.writer.forget(Number(h));
        switch (r.kind) {
            case ResourceKind.Buffer: {
                if (r.lock?.readOnly) {
                    memory.free(r.lock.address);
                }
                if (r.shadow) {
                    memory.free(r.shadow);
                }
                const d = this.resources.get(r.device);
                if (d?.kind === ResourceKind.Device && d.indices === h) {
                    d.indices = 0n;
                }
                break;
            }
            case ResourceKind.Surface:
                if (r.parent) {
                    this.drop(r.parent);
                }
                break;
            case ResourceKind.Texture:
                if (r.locks) {
                    for (const lock of r.locks.values()) {
                        memory.free(lock.address);
                    }
                }
                break;
            case ResourceKind.Chain:
                if (r.additional) {
                    this.drop(r.additional);
                }
                break;
            case ResourceKind.Device:
                r.overlay.dispose();
                for (const old of [r.color, r.depth, r.back, r.windowDepth]) {
                    this.drop(old);
                }
                break;
        }
        return 0;
    }

    /** A validated Create call reserves its result before the worker creates the actual COM object. */
    private create(op: RenderOp, args: Args, resource: Resource, data?: Uint8Array): bigint {
        const h = this.reserve(resource);
        this.writer.send(op, Number(h), args, data);
        return h;
    }

    /** GetBackBuffer and GetRenderTarget return the same pointer and take one caller-owned reference on each side. */
    private getSurface(op: RenderOp, args: Args, h: bigint): bigint {
        if (!this.retain(h)) {
            return 0n;
        }
        this.writer.send(op, Number(h), args);
        return h;
    }

    /** IDirect3DDevice9::SetRenderTarget and SetDepthStencilSurface update the mirror in command order. */
    private setSurface(op: RenderOp, args: Args, d: Device): number {
        const depth = op.name === 'SetDepthStencilSurface';
        const h = args[depth ? 2 : 3] as bigint;
        const s = this.resources.get(h);
        if (!depth && args[2] !== 0) {
            return D3DERR_INVALIDCALL;
        }
        if ((!depth || h) && (s?.kind !== ResourceKind.Surface || s.device !== args[1] ||
            (depth ? s.surfaceKind !== SurfaceKind.Depth : s.surfaceKind !== SurfaceKind.Target && s.surfaceKind !== SurfaceKind.Window))) {
            return D3DERR_INVALIDCALL;
        }
        this.writer.send(op, 0, args);
        const previous = depth ? d.depth : d.color;
        if (h !== previous) {
            this.retain(h);
            if (depth) {
                d.depth = h;
            } else {
                d.color = h;
            }
            this.drop(previous);
        }
        return D3D_OK;
    }

    /** IDirect3DDevice9::Create* resources, Reset and implicit swap-chain queries. */
    private deviceResource(op: RenderOp, a: Args, d: Device): bigint | number {
        const device = a[1] as bigint;
        switch (op.name) {
            case 'Reset':
            case 'CreateAdditionalSwapChain': {
                if (op.name === 'Reset' && this.lost) {
                    return D3DERR_DEVICELOST;
                }
                const size = d.overlay.getSize();
                const params = presentParameters(a[2], size.width, size.height);
                returnBackBufferSize(a[2], params);
                const data = params ? new Uint8Array(params.buffer) : undefined;
                if (op.name === 'Reset') {
                    const old = [d.color, d.depth, d.back, d.windowDepth];
                    this.windowSurfaces(device, d, size.width, size.height);
                    this.writer.send(op, Number(d.back), a, data);
                    for (const h of old) {
                        this.drop(h);
                    }
                    return D3D_OK;
                }
                if (!params || params[0] <= 0 || params[1] <= 0 || !renderTargetFormat(params[2] || 22)) {
                    return 0n;
                }
                const chain = { kind: ResourceKind.Chain as const, device, additional: 0n };
                const h = this.reserve(chain);
                chain.additional = this.reserve({
                    kind: ResourceKind.Surface, surfaceKind: SurfaceKind.Target, device, width: params[0], height: params[1],
                    format: params[2] || 22, parent: 0n, level: 0, samples: params[3] > 1 ? 4 : 1
                });
                this.writer.send(op, Number(h), a, data);
                return h;
            }
            case 'GetRenderTarget':
                return a[2] === 0 ? this.getSurface(op, a, d.color) : 0n;
            case 'GetDepthStencilSurface':
                return this.getSurface(op, a, d.depth);
            case 'GetBackBuffer':
                return a[2] === 0 && a[3] === 0 && a[4] === 0 ? this.getSurface(op, a, d.back) : 0n;
            case 'GetSwapChain':
                return a[2] === 0 ? this.create(op, a, { kind: ResourceKind.Chain, device, additional: 0n }) : 0n;
            case 'CreateEventQuery':
                return this.create(op, a, { kind: ResourceKind.Object });
            case 'CreateVertexBuffer':
            case 'CreateIndexBuffer': {
                const index = op.name === 'CreateIndexBuffer';
                if (a[2] <= 0 || (index && a[4] !== 101 && a[4] !== 102)) {
                    return 0n;
                }
                const upload = this.uploads.get(index ? 'jagdx/IDirect3DIndexBuffer' : 'jagdx/IDirect3DVertexBuffer')!;
                return this.create(op, a, {
                    kind: ResourceKind.Buffer, device, size: a[2], dynamic: !!(a[3] & D3DUSAGE_DYNAMIC),
                    shadow: 0n, lock: null, upload, writes: new GeometryWrites(a[2])
                });
            }
            case 'CreateVertexDeclaration': {
                if (!a[2]) {
                    return 0n;
                }
                const data = memory.tail(a[2]);
                const elements = declarationElements(data);
                return elements ? this.create(op, a, { kind: ResourceKind.Object }, data.subarray(0, (elements.length + 1) * 8)) : 0n;
            }
            case 'CreateVertexShader':
            case 'CreatePixelShader': {
                const code: Int8Array | null = a[2];
                if (!code || !createShader(code, op.name === 'CreateVertexShader' ? ShaderStage.Vertex : ShaderStage.Fragment)) {
                    return 0n;
                }
                return this.create(op, a, { kind: ResourceKind.Object }, new Uint8Array(code.buffer, code.byteOffset, code.byteLength));
            }
            case 'CreateTexture':
            case 'CreateCubeTexture':
            case 'CreateVolumeTexture': {
                const desc = op.name === 'CreateTexture' ? textureDescription(TextureKind.TwoD, a[2], a[3], 1, a[4], a[5], a[6], a[7])
                    : op.name === 'CreateCubeTexture' ? textureDescription(TextureKind.Cube, a[2], a[2], 1, a[3], a[4], a[5], a[6])
                        : textureDescription(TextureKind.ThreeD, a[2], a[3], a[4], a[5], a[6], a[7], a[8]);
                return desc ? this.create(op, a, { kind: ResourceKind.Texture, device, desc }) : 0n;
            }
            case 'CreateRenderTarget':
            case 'CreateDepthStencilSurface':
            case 'CreateOffscreenPlainSurface': {
                const surfaceKind = op.name === 'CreateRenderTarget' ? SurfaceKind.Target : op.name === 'CreateDepthStencilSurface' ? SurfaceKind.Depth : SurfaceKind.Memory;
                if (a[2] <= 0 || a[3] <= 0 || (surfaceKind === SurfaceKind.Target && !renderTargetFormat(a[4])) ||
                    (surfaceKind === SurfaceKind.Memory && a[4] !== 21 && a[4] !== 22)) {
                    return 0n;
                }
                return this.create(op, a, {
                    kind: ResourceKind.Surface, surfaceKind, device, width: a[2], height: a[3], format: a[4],
                    parent: 0n, level: 0, samples: surfaceKind !== SurfaceKind.Memory && a[5] > 1 ? 4 : 1
                });
            }
            default:
                throw new Error('Unknown jagdx resource operation ' + op.name);
        }
    }

    /** IDirect3DVertexBuffer9/IndexBuffer9::Lock returns a raw address or installs a tracked jagdx.GeometryBuffer view. */
    private lockBuffer(buffer: BufferMirror, offset: number, size: number, flags: number, out?: LockBufferStruct): bigint {
        if (!offset && !size) {
            size = buffer.size;
        }
        if (buffer.lock || offset < 0 || size <= 0 || offset + size > buffer.size) {
            return 0n;
        }
        if (!buffer.shadow) {
            buffer.shadow = memory.allocate(buffer.size);
        }
        let address = buffer.shadow + BigInt(offset);
        const readOnly = !!(flags & D3DLOCK_READONLY);
        if (readOnly) {
            const copy = memory.allocate(size);
            if (!(flags & D3DLOCK_DISCARD)) {
                memory.view(copy, size).set(memory.view(address, size));
            }
            address = copy;
        } else if (!buffer.dynamic && (flags & D3DLOCK_DISCARD)) {
            memory.view(address, size).fill(0);
            buffer.writes.include(offset, size);
        }
        buffer.lock = { address, offset, length: size, readOnly };
        if (out) {
            out.set(address, size);
            if (!readOnly) {
                out.geometryOffset = offset;
                out.geometryWrites = buffer.writes;
            }
        } else if (!readOnly) {
            buffer.writes.addressExposed = true;
        }
        return address;
    }

    /** IDirect3DVertexBuffer9/IndexBuffer9::Unlock publishes geometry writes in call order. Escaped addresses require the full locked range. */
    private unlockBuffer(handle: bigint, buffer: BufferMirror): void {
        const lock = buffer.lock;
        if (!lock) {
            return;
        }
        if (lock.readOnly) {
            memory.free(lock.address);
        } else {
            const writes = buffer.writes, limit = lock.offset + lock.length;
            const first = writes.addressExposed ? lock.offset : Math.max(lock.offset, writes.first);
            const end = writes.addressExposed ? limit : Math.min(limit, writes.end);
            if (first < end) {
                const bytes = memory.view(buffer.shadow + BigInt(first), end - first);
                this.writer.send(buffer.upload, 0, [null, handle, first, bytes.length, 0, 0n], bytes);
                writes.published(first, end);
            }
        }
        buffer.lock = null;
    }

    /** IDirect3D{Vertex,Index}Buffer9 bulk transfers and raw-address locks share the persistent native-memory shadow. */
    private buffer(op: RenderOp, a: Args, buffer: BufferMirror): bigint | number | void {
        const offset = a[2], size = a[3];
        if (op.name === 'Unlock') {
            return this.unlockBuffer(a[1], buffer);
        }
        if (op.name === 'Lock') {
            return this.lockBuffer(buffer, offset, size, a[4]);
        }
        if (offset < 0 || size < 0 || offset + size > buffer.size) {
            return D3DERR_INVALIDCALL;
        }
        if (!size && op.name === 'Upload') {
            return D3D_OK;
        }
        if (!memory.owns(Number(a[5]), size)) {
            return D3DERR_INVALIDCALL;
        }
        if (!size) {
            return D3D_OK;
        }
        if (!buffer.shadow) {
            buffer.shadow = memory.allocate(buffer.size);
        }
        const address = buffer.shadow + BigInt(offset);
        const shadow = memory.view(address, size), external = memory.view(a[5], size);
        if (op.download) {
            external.set(shadow);
        } else {
            shadow.set(external);
            this.writer.send(op, 0, a, shadow);
            buffer.writes.published(offset, offset + size);
        }
        return D3D_OK;
    }

    /** IDirect3D{Surface,Texture,CubeTexture,VolumeTexture} Upload and Download respect every caller row pitch. */
    private pixels(op: RenderOp, a: Args, r: Extract<Resource, { kind: ResourceKind.Surface | ResourceKind.Texture }>): number {
        let bytes: number, row: number, pitch: number;
        if (r.kind === ResourceKind.Surface) {
            const x = a[2], y = a[3], w = a[4], h = a[5];
            if (r.surfaceKind === SurfaceKind.Depth || !surfaceRectFits(r, x, y, w, h) ||
                (!r.parent && r.format !== 21 && r.format !== 22)) {
                return D3DERR_INVALIDCALL;
            }
            row = w * textureFormat(r.format)!.bytes;
            pitch = a[6] || row;
            bytes = (h - 1) * pitch + row;
        } else {
            const t = r.desc, cube = t.kind === TextureKind.Cube, volume = t.kind === TextureKind.ThreeD;
            const i = cube ? 3 : 2, j = volume ? i + 4 : i + 3;
            row = a[j] * t.format.bytes;
            pitch = a[volume ? j + 3 : j + 2] || row;
            bytes = textureTransferBytes(t, cube ? a[2] : 0, a[i], a[i + 1], a[i + 2], volume ? a[i + 3] : 0,
                a[j], a[j + 1], volume ? a[j + 2] : 1, pitch);
        }
        const address = a[a.length - 1];
        if (bytes < 0 || pitch < row || !memory.owns(Number(address), bytes)) {
            return D3DERR_INVALIDCALL;
        }
        const data = memory.view(address, bytes);
        if (!op.download) {
            this.writer.send(op, 0, a, data);
            return D3D_OK;
        }
        this.ensureReply(bytes);
        const ring = this.writer.ring;
        Atomics.store(ring.control, Control.ReplyDone, 0);
        this.writer.send(op, 0, a, undefined, bytes);
        this.writer.flush();
        ring.waitFor(() => Atomics.load(ring.control, Control.ReplyDone) !== 0);
        const result = Atomics.load(ring.control, Control.Result);
        if (result === D3D_OK) {
            const pixels = new Uint8Array(this.reply, 0, bytes);
            if (pitch === row) {
                data.set(pixels);
            } else {
                for (let at = 0; at < bytes; at += pitch) {
                    data.set(pixels.subarray(at, at + row), at);
                }
            }
        }
        return result;
    }

    /** Grows the synchronous readback area and supports engines limited to fixed-size shared buffers. */
    private ensureReply(size: number): void {
        this.reply = growRenderReply(this.worker, this.writer.ring, this.reply, size);
    }

    /** Links each jagdx draw or state native to the worker command for its JNI descriptor. */
    link(op: RenderOp, peer = false): (args: Args) => unknown {
        const submit = (a: Args): number => {
            this.writer.send(op, 0, a);
            return D3D_OK;
        };
        switch (op.name) {
            case 'TestCooperativeLevel': {
                // 647 must enter Reset to release its swap chain. 742 can decline Reset on resize.
                const lost = peer ? D3DERR_DEVICENOTRESET : D3DERR_DEVICELOST;
                return () => this.lost ? lost : D3D_OK;
            }
            case 'SetTexture': case 'SetSamplerState': case 'SetVertexDeclaration': case 'SetVertexShader': case 'SetPixelShader':
            case 'SetViewport': case 'SetScissorRect': case 'Clear': case 'GetRenderTargetData':
                return submit;
            case 'SetRenderState': case 'SetRenderStateb': case 'SetRenderStatef':
                return a => a[2] < 0 || a[2] >= 256 ? D3DERR_INVALIDCALL : submit(a);
            case 'SetTextureStageState':
                return a => a[2] < 0 || a[2] >= 8 || a[3] < 0 || a[3] >= 33 ? D3DERR_INVALIDCALL : submit(a);
            case 'SetStreamSource':
                return a => a[2] < 0 || a[2] >= 16 ? D3DERR_INVALIDCALL : submit(a);
            case 'SetIndices':
                return a => {
                    const d = this.resources.get(a[1]);
                    if (d?.kind === ResourceKind.Device) {
                        d.indices = this.resources.has(a[2]) ? a[2] : 0n;
                    }
                    return submit(a);
                };
            case 'DrawPrimitive':
                return a => a[2] < 1 || a[2] > 6 || a[3] < 0 || a[4] < 0 ? D3DERR_INVALIDCALL : submit(a);
            case 'DrawIndexedPrimitive': case 'DrawIndexedPrimitiveIB': {
                const explicit = op.name === 'DrawIndexedPrimitiveIB', i = explicit ? 3 : 2;
                return a => {
                    if (a[i] < 1 || a[i] > 6 || a[i + 4] < 0 || a[i + 5] < 0) {
                        return D3DERR_INVALIDCALL;
                    }
                    if (explicit) {
                        if (!this.resources.has(a[2])) {
                            return D3DERR_INVALIDCALL;
                        }
                    } else {
                        const d = this.resources.get(a[1]);
                        if (d?.kind !== ResourceKind.Device || !d.indices) {
                            return D3DERR_INVALIDCALL;
                        }
                    }
                    return submit(a);
                };
            }
            case 'SetVertexShaderConstantF': case 'SetPixelShaderConstantF': {
                const limit = op.name === 'SetPixelShaderConstantF' ? DIRECT3D_PIXEL_CONSTANTS : DIRECT3D_VERTEX_CONSTANTS;
                const array = op.fields[2] === '[F';
                // Both JNI forms set the same D3D registers. The FIFO payload is already aligned for the float[] form.
                const wire = array ? op : renderOps.find(candidate => candidate.name === op.name && candidate.fields[2] === '[F')!;
                return a => {
                    const count = a[4], size = count * 16;
                    if (a[2] < 0 || count < 0 || a[2] + count > limit) {
                        return D3DERR_INVALIDCALL;
                    }
                    let bytes: Uint8Array | null;
                    if (array) {
                        const values: Float32Array | null = a[3];
                        if (!values) {
                            return D3DERR_INVALIDCALL;
                        }
                        bytes = new Uint8Array(values.buffer, values.byteOffset, Math.min(size, values.byteLength));
                    } else {
                        bytes = memory.tryView(a[3], size);
                        if (bytes === null) {
                            return D3DERR_INVALIDCALL;
                        }
                    }
                    this.writer.shaderConstants(wire, a, bytes);
                    return D3D_OK;
                };
            }
            default:
                return a => this.call(op, a);
        }
    }

    /** Routes the remaining jagdx COM calls to their resource mirrors, pixel transfers or worker commands. */
    private call(op: RenderOp, a: Args): unknown {
        const h = a[1] as bigint;
        switch (op.name) {
            case 'AddRef':
                this.writer.send(op, 0, a);
                return this.retain(h);
            case 'Release': case 'Destroy':
                this.writer.send(op, 0, a);
                return this.drop(h);
            case 'Issue': case 'IsSignaled': case 'BeginScene': case 'EndScene':
                return D3D_OK;
            case 'SetLight':
                if (a[2] < 0 || !peerObject(a[3])) {
                    return D3DERR_INVALIDCALL;
                }
                break;
            case 'SetFVF':
                if ((a[2] & 0xe) !== 0 && (a[2] & 0xe) !== 2) {
                    return D3DERR_INVALIDCALL;
                }
                break;
            case 'LightEnable':
                if (a[2] < 0 || a[2] >= 8) {
                    return false;
                }
                this.writer.send(op, 0, a);
                return true;
            case 'SetTransform': {
                const m: Float32Array | null = a[3];
                if (!m || m.length < 16) {
                    return D3DERR_INVALIDCALL;
                }
                this.writer.send(op, 0, a, new Uint8Array(m.buffer, m.byteOffset, 64));
                return D3D_OK;
            }
            case 'SetRenderTarget': case 'SetDepthStencilSurface': {
                const d = this.resources.get(h);
                return d?.kind === ResourceKind.Device ? this.setSurface(op, a, d) : D3DERR_INVALIDCALL;
            }
            case 'GetSurfaceLevel': {
                const r = this.resources.get(h), level = a[2];
                if (r?.kind !== ResourceKind.Texture || level < 0 || level >= r.desc.levels) {
                    return 0n;
                }
                this.retain(h);
                return this.create(op, a, {
                    kind: ResourceKind.Surface, device: r.device, surfaceKind: SurfaceKind.Target, parent: h, level, samples: 1,
                    width: Math.max(1, r.desc.width >> level), height: Math.max(1, r.desc.height >> level), format: r.desc.format.d3d
                });
            }
            case 'Upload': case 'Download': case 'Lock': case 'Unlock': {
                const r = this.resources.get(h);
                if (r?.kind === ResourceKind.Buffer) {
                    return this.buffer(op, a, r);
                }
                if (r?.kind === ResourceKind.Texture || r?.kind === ResourceKind.Surface) {
                    return this.pixels(op, a, r);
                }
                return op.name === 'Lock' ? 0n : D3DERR_INVALIDCALL;
            }
            case 'UpdateTexture': {
                const src = this.resources.get(a[2]), dst = this.resources.get(a[3]);
                if (src?.kind !== ResourceKind.Texture || dst?.kind !== ResourceKind.Texture || src.device !== h || dst.device !== h ||
                    updateTextureLevel(src.desc, dst.desc) < 0) {
                    return D3DERR_INVALIDCALL;
                }
                break;
            }
            case 'StretchRect': {
                const src = this.resources.get(a[2]), dst = this.resources.get(a[7]);
                if (src?.kind !== ResourceKind.Surface || dst?.kind !== ResourceKind.Surface || src.surfaceKind === SurfaceKind.Depth || dst.surfaceKind === SurfaceKind.Depth ||
                    !surfaceRectFits(src, a[3], a[4], a[5], a[6]) || !surfaceRectFits(dst, a[8], a[9], a[10], a[11])) {
                    return D3DERR_INVALIDCALL;
                }
                if (src.surfaceKind === SurfaceKind.Memory || dst.surfaceKind === SurfaceKind.Memory) {
                    if (a[5] !== a[10] || a[6] !== a[11]) {
                        return D3DERR_INVALIDCALL;
                    }
                } else {
                    // Window reads use its single-sample resolve. A texture level can have several different COM aliases.
                    const samples = src.surfaceKind === SurfaceKind.Window ? 1 : src.samples;
                    const sameImage = src === dst || (src.parent && src.parent === dst.parent && src.level === dst.level) ||
                        (src.surfaceKind === SurfaceKind.Window && dst.surfaceKind === SurfaceKind.Window && src.device === dst.device);
                    if (sameImage && samples === dst.samples) {
                        return D3DERR_INVALIDCALL;
                    }
                    if (samples > 1 && dst.samples > 1 && (a[5] !== src.width || a[6] !== src.height || a[10] !== dst.width ||
                        a[11] !== dst.height || src.width !== dst.width || src.height !== dst.height || (src.format === 113) !== (dst.format === 113))) {
                        return D3DERR_INVALIDCALL;
                    }
                }
                break;
            }
            case 'Present':
                if (this.resources.get(h)?.kind !== ResourceKind.Chain) {
                    return D3DERR_INVALIDCALL;
                }
                if (this.lost) {
                    return E_FAIL;
                }
                this.writer.present(op, a);
                return D3D_OK;
            default: {
                const r = this.resources.get(h);
                if (r?.kind === ResourceKind.Device) {
                    return this.deviceResource(op, a, r);
                }
                if (r?.kind === ResourceKind.Chain && op.name === 'GetBackBuffer' && !a[2] && !a[3]) {
                    const d = this.resources.get(r.device);
                    return this.getSurface(op, a, r.additional || (d?.kind === ResourceKind.Device ? d.back : 0n));
                }
                return 0n;
            }
        }
        this.writer.send(op, 0, a);
        return D3D_OK;
    }

    /** jagdx.IDirect3DDevice._CreateVertexDeclaration snapshots each Java int in the VertexElementCollection. */
    peerDeclaration(elements: readonly VertexElement[]): bigint {
        return this.create(peerDeclarationOp, [], { kind: ResourceKind.Object }, packVertexElements(elements));
    }

    /** jagdx.IDirect3DDevice.SetLight copies the peer's D3DLIGHT9 before Java can change or release it. */
    peerLight(device: bigint, index: number, value: LightStruct | null): number {
        if (!value || index < 0) {
            return D3DERR_INVALIDCALL;
        }
        if (index < 8) {
            packLight(value, this.light);
            this.writer.send(peerLightOp, 0, [null, device, index, value.type], this.lightBytes);
        }
        return D3D_OK;
    }

    /** jagdx.GeometryBuffer exposes the actual size and address assigned by the most recent successful buffer Lock. */
    peerBufferLock(handle: bigint): Lock | null {
        const r = this.resources.get(handle);
        return r?.kind === ResourceKind.Buffer ? r.lock : null;
    }

    /** jagdx.IDirect3DVertexBuffer/IndexBuffer.Lock(IIILjagdx/GeometryBuffer;)I writes into the applet's existing peer. */
    lockPeerBuffer(handle: bigint, offset: number, size: number, flags: number, out: LockBufferStruct | null): number {
        const buffer = this.resources.get(handle);
        return buffer?.kind === ResourceKind.Buffer && out && this.lockBuffer(buffer, offset, size, flags, out) ? D3D_OK : D3DERR_INVALIDCALL;
    }

    /** jagdx.LockRect and LockBox give Java writable native memory for one texture face and mip. */
    lockPeerTexture(handle: bigint, face: number, level: number, x: number, y: number, z: number, width: number,
        height: number, depth: number, flags: number, out: LockBufferStruct | null): number {
        const r = this.resources.get(handle);
        if (r?.kind !== ResourceKind.Texture || !out) {
            return D3DERR_INVALIDCALL;
        }
        return lockTextureRegion(r.desc, r.locks ??= new Map(), face, level, x, y, z, width, height, depth, flags, out);
    }

    /** jagdx.UnlockRect and UnlockBox enqueue the packed PixelBuffer before its native allocation is freed. */
    unlockPeerTexture(handle: bigint, face: number, level: number): boolean {
        const r = this.resources.get(handle);
        if (r?.kind !== ResourceKind.Texture || !r.locks) {
            return false;
        }
        return unlockTextureRegion(r.locks, face, level, ({ x, y, z, width, height, depth, address }) => {
            switch (r.desc.kind) {
                case TextureKind.Cube:
                    return this.pixels(this.uploads.get('jagdx/IDirect3DCubeTexture')!, [null, handle, face, level, x, y, width, height, 0, 0, address], r);
                case TextureKind.ThreeD:
                    return this.pixels(this.uploads.get('jagdx/IDirect3DVolumeTexture')!, [null, handle, level, x, y, z, width, height, depth, 0, 0, address], r);
                case TextureKind.TwoD:
                    return this.pixels(this.uploads.get('jagdx/IDirect3DTexture')!, [null, handle, level, x, y, width, height, 0, 0, address], r);
            }
        });
    }
}

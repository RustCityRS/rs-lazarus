// Copied by rs-lazarus from its std/src/gpu/dx/peer-bindings.ts into the RuneScape 3 (rev 818)
// client (built 2014-08-11), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { ScriptClass, ScriptNative } from '../../jvm/jni';
import * as memory from '../../natives/memory';
import { attachPeer, nativeOf, type NativeObject } from '../../natives/peers';
import { jagdxBindings } from '../../natives/jagdx/bindings';
import {
    SurfaceKind,
    D3D_OK, D3DERR_INVALIDCALL, SurfaceResource, surfaceRectFits,
    type ElementListStruct, type LightStruct, type LockBufferStruct,
} from '../../natives/jagdx/resources';
import { peerDeclarationSignature, peerDeviceSignature, peerLightOp, renderOps } from './render-abi';
import type { RenderClient } from './render-client';

/** jaclib.IUnknownReference owns one worker COM reference for each Java output peer. */
class WorkerPeer implements NativeObject {
    /** The worker's COM name and its IUnknown.Release binding belong to the device that produced this peer. */
    constructor(readonly handle: bigint, private readonly release: ScriptNative) {
    }

    /** PeerReference.setPeer, explicit release and the peer tracker all release the same COM reference. */
    dispose(): void {
        this.release(null, this.handle);
    }
}

/** jagdx instance natives unwrap a jaclib.Peer or a null COM argument. */
function workerHandle(peer: object | null): bigint {
    const object = nativeOf<WorkerPeer>(peer);
    return object instanceof WorkerPeer ? object.handle : 0n;
}

/** jagdx._Create* and _Get* fill their caller's output peer only after successful creation. */
function attach(out: object, handle: bigint, release: ScriptNative): number {
    if (!handle) return D3DERR_INVALIDCALL;
    try {
        attachPeer(out, new WorkerPeer(handle, release));
    } catch (error) {
        release(null, handle);
        throw error;
    }
    return D3D_OK;
}

/** Dispatches an instance native on the worker peer or on its original page-side COM object. */
function bindPeer(classes: Record<string, ScriptClass>, owner: string, signature: string, remote: ScriptNative): void {
    const natives = classes[owner].natives as Record<string, ScriptNative>;
    const original = jagdxBindings[owner].natives[signature];
    natives[signature] = function (self) {
        const handle = workerHandle(self);
        if (!handle) return Reflect.apply(original, null, arguments);
        arguments[0] = handle;
        return Reflect.apply(remote, null, arguments);
    };
}

/** Links peer device state, draws and COM out-parameters to the corresponding shared handle operations. */
function bindComMethods(classes: Record<string, ScriptClass>, client: RenderClient, owner: string, release: ScriptNative): void {
    const operations = new Map(renderOps.filter(op => op.owner === owner).map(op => [op.name + op.descriptor, op]));
    const natives = classes[owner].natives as Record<string, ScriptNative>;
    // These peer-created surfaces live in jaclib's native heap and are accessed by LockRect and StretchRect.
    const memoryCreates = new Set(['_CreateOffscreenPlainSurface', '_CreateRenderTarget', '_CreateDepthStencilSurface']);
    for (const [signature, original] of Object.entries(jagdxBindings[owner].natives)) {
        const pos = signature.indexOf('('), name = signature.slice(0, pos), desc = signature.slice(pos);
        if (desc.startsWith('(J') || name === 'StretchRect' || name === 'SetLight' || signature === peerDeclarationSignature || memoryCreates.has(name)) continue;
        const output = name.startsWith('_');
        let params = desc.slice(1, desc.indexOf(')'));
        if (output) params = params.replace(/Ljagdx\/IDirect3D\w+;$/, '');
        params = params.replace(/Ljagdx\/IDirect3D\w+;/g, 'J');
        const op = operations.get((output ? name.slice(1) : name) + '(J' + params + ')' + (output ? 'J' : desc.slice(-1)));
        if (!op) continue;
        const args = new Array(op.fields.length + 1).fill(null);
        const peers = op.fields.flatMap((field, i) => i > 0 && field === 'J' ? [i] : []);
        const objects = op.fields.flatMap((field, i) => field.startsWith('[') || field.startsWith('L') ? [i + 1] : []);
        const backBuffer = op.name === 'GetBackBuffer';
        const remote = client.link(op, true);
        natives[signature] = function (self) {
            const handle = workerHandle(self);
            if (!handle) return Reflect.apply(original, null, arguments);
            const out = output ? arguments[op.fields.length] : null;
            if (output && !out) return D3DERR_INVALIDCALL;
            args[1] = handle;
            // The peer GetBackBuffer methods always refer to the implicit back buffer.
            for (let i = 1; i < op.fields.length; i++) args[i + 1] = backBuffer ? 0 : arguments[i];
            for (const slot of peers) args[slot + 1] = workerHandle(arguments[slot]);
            try {
                const value = remote(args);
                return output ? attach(out, value as bigint, release) : value;
            } finally {
                for (const slot of objects) args[slot] = null;
            }
        };
    }
}

/** IDirect3DDevice.StretchRect between the worker's window and a lockable, page-owned jagdx.IDirect3DSurface. */
function stretchPeerSurface(transfer: Readonly<Record<string, ScriptNative>>, stretch: ScriptNative,
    device: bigint, source: object | null, sx: number, sy: number, sw: number, sh: number,
    dest: object | null, dx: number, dy: number, dw: number, dh: number): unknown {
    const src = nativeOf<SurfaceResource | WorkerPeer>(source), dst = nativeOf<SurfaceResource | WorkerPeer>(dest);
    if (src instanceof WorkerPeer && dst instanceof WorkerPeer) return stretch(null, device, src.handle, sx, sy, sw, sh, dst.handle, dx, dy, dw, dh, 1);
    if (!src || !dst || sw !== dw || sh !== dh) return D3DERR_INVALIDCALL;
    if (src instanceof SurfaceResource && (src.kind !== SurfaceKind.Memory || !surfaceRectFits(src, sx, sy, sw, sh))) return D3DERR_INVALIDCALL;
    if (dst instanceof SurfaceResource && (dst.kind !== SurfaceKind.Memory || !surfaceRectFits(dst, dx, dy, dw, dh))) return D3DERR_INVALIDCALL;
    if (src instanceof WorkerPeer && dst instanceof SurfaceResource) {
        const address = dst.address() + BigInt((dy * dst.width + dx) * 4);
        return transfer['Download(JIIIIIIJ)I'](null, src.handle, sx, sy, sw, sh, dst.width * 4, 0, address);
    }
    if (src instanceof SurfaceResource && dst instanceof WorkerPeer) {
        const address = src.address() + BigInt((sy * src.width + sx) * 4);
        return transfer['Upload(JIIIIIIJ)I'](null, dst.handle, dx, dy, dw, dh, src.width * 4, 0, address);
    }
    if (!(src instanceof SurfaceResource) || !(dst instanceof SurfaceResource)) return D3DERR_INVALIDCALL;
    for (let line = 0; line < sh; line++) {
        const from = src.address() + BigInt(((sy + line) * src.width + sx) * 4);
        const to = dst.address() + BigInt(((dy + line) * dst.width + dx) * 4);
        memory.view(to, sw * 4).set(memory.view(from, sw * 4));
    }
    return D3D_OK;
}

/** IDirect3DVertexBuffer and IDirect3DIndexBuffer return HRESULTs and write their lock address into a GeometryBuffer peer. */
function bindGeometryBuffer(classes: Record<string, ScriptClass>, client: RenderClient, owner: string): void {
    const shared = classes[owner].natives;
    bindPeer(classes, owner, 'Lock(IIILjagdx/GeometryBuffer;)I', (h, offset, size, flags, out) =>
        client.lockPeerBuffer(h, offset, size, flags, nativeOf<LockBufferStruct>(out)));
    bindPeer(classes, owner, 'Unlock()I', h => {
        if (!client.peerBufferLock(h)) return D3DERR_INVALIDCALL;
        shared['Unlock(J)V'](null, h);
        return D3D_OK;
    });
    const update = owner === 'jagdx/IDirect3DVertexBuffer' ? '_Update(JIII)Z' : '_Update(JII)Z';
    bindPeer(classes, owner, update, (h, address, offset, size, flags = 0) =>
        shared['Upload(JIIIJ)I'](null, h, offset, size, flags, address) === D3D_OK);
}

/** jagdx.dll's IDirect3D peer ABI, including the native-memory views written synchronously by Java. */
export function installPeerBindings(classes: Record<string, ScriptClass>, client: RenderClient): void {
    const adapter = classes['jagdx/IDirect3D'].natives as Record<string, ScriptNative>;
    const localCreate = adapter[peerDeviceSignature], release = classes['jagdx/IUnknown'].natives['Release(J)I'];
    adapter[peerDeviceSignature] = function (_self, _index, _type, canvas, _flags, params, out) {
        if (!out) return D3DERR_INVALIDCALL;
        const device = client.createDevice(canvas, params);
        return device ? attach(out, device, release) : Reflect.apply(localCreate, null, arguments);
    };

    const device = 'jagdx/IDirect3DDevice';
    bindComMethods(classes, client, device, release);
    bindComMethods(classes, client, 'jagdx/IDirect3DSwapChain', release);
    bindPeer(classes, device, peerDeclarationSignature, (_h, collection, out) => {
        const elements = nativeOf<ElementListStruct>(collection);
        return elements && out ? attach(out, client.peerDeclaration(elements.elements), release) : D3DERR_INVALIDCALL;
    });
    bindPeer(classes, device, peerLightOp.name + peerLightOp.descriptor, (h, index, light) => client.peerLight(h, index, nativeOf<LightStruct>(light)));
    const stretch = classes[device].natives['StretchRect(JJIIIIJIIIII)I'];
    bindPeer(classes, device, 'StretchRect(Ljagdx/IDirect3DSurface;IIIILjagdx/IDirect3DSurface;IIIII)I',
        (h, src, sx, sy, sw, sh, dst, dx, dy, dw, dh) =>
            stretchPeerSurface(classes['jagdx/IDirect3DSurface'].natives, stretch, h, src, sx, sy, sw, sh, dst, dx, dy, dw, dh));

    bindGeometryBuffer(classes, client, 'jagdx/IDirect3DVertexBuffer');
    bindGeometryBuffer(classes, client, 'jagdx/IDirect3DIndexBuffer');
    const texture = 'jagdx/IDirect3DTexture', cube = 'jagdx/IDirect3DCubeTexture', volume = 'jagdx/IDirect3DVolumeTexture';
    bindPeer(classes, texture, 'LockRect(IIIIIILjagdx/PixelBuffer;)I', (h, level, x, y, w, height, flags, out) =>
        client.lockPeerTexture(h, 0, level, x, y, 0, w, height, 1, flags, nativeOf(out)));
    bindPeer(classes, cube, 'LockRect(IIIIIIILjagdx/PixelBuffer;)I', (h, face, level, x, y, w, height, flags, out) =>
        client.lockPeerTexture(h, face, level, x, y, 0, w, height, 1, flags, nativeOf(out)));
    bindPeer(classes, volume, 'LockBox(IIIIIIIILjagdx/PixelBuffer;)I', (h, level, x, y, z, w, height, depth, flags, out) =>
        client.lockPeerTexture(h, 0, level, x, y, z, w, height, depth, flags, nativeOf(out)));
    bindPeer(classes, texture, 'UnlockRect(I)Z', (h, level) => client.unlockPeerTexture(h, 0, level));
    bindPeer(classes, cube, 'UnlockRect(II)Z', (h, face, level) => client.unlockPeerTexture(h, face, level));
    bindPeer(classes, volume, 'UnlockBox(I)Z', (h, level) => client.unlockPeerTexture(h, 0, level));
}

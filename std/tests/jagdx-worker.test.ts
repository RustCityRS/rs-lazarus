import { RenderBackend } from '../src/gpu/worker/connection';
import { expect, spyOn, test } from 'bun:test';
import * as gpu from '../src/gpu';
import { Class } from '../src/java/lang/Class';
import { JniMethod, jniLoadFile, registerJniClass, registerScriptLibrary } from '../src/jvm/jni';
import * as memory from '../src/natives/memory';
import { attachPeer, createPeer, nativeOf, release } from '../src/natives/peers';
import { jagdxBindings, jagdxNative } from '../src/natives/jagdx/bindings';
import { deviceContextSignature, PAYLOAD_CHUNK, peerDeviceSignature, renderOps } from '../src/gpu/dx/render-abi';
import { RenderClient } from '../src/gpu/dx/render-client';
import { D3D_OK, D3DERR_DEVICELOST, D3DERR_DEVICENOTRESET, D3DERR_INVALIDCALL, D3DLOCK_DISCARD, D3DLOCK_READONLY, D3DUSAGE_DYNAMIC, E_FAIL, LockBufferStruct } from '../src/natives/jagdx/resources';
import { Control, RenderRing, RenderWriter } from '../src/gpu/dx/render-ring';
import { RenderReplay } from '../src/gpu/dx/render-worker';
import { onNextBrowserTurn } from '../src/web/browser-turn';

test('the applet loads its optional native backend once, and a synchronous load keeps already-linked natives', async () => {
    const loader = Class.forName('java.lang.Runtime')!.getDeclaredMethod('load0', []);
    for (const synchronous of [false, true]) {
        const name = synchronous ? 'renderSyncTest' : 'renderAsyncTest', owner = name + '/Device';
        const local = { [owner]: { natives: { 'Create()I': () => 1 } } };
        const remote = { [owner]: { natives: { 'Create()I': () => 2 } } };
        let count = 0, ready!: () => void;
        registerScriptLibrary(name, local, async () => {
            count++;
            await new Promise<void>(resolve => { ready = resolve; });
            return remote;
        });
        expect(count).toBe(0);
        const path = '/libs/' + name + '.dll';
        const first = loader.invoke(null, [null, path]);
        const second = loader.invoke(null, [null, path]);
        expect(first).toBe(second);
        expect(count).toBe(1);
        if (synchronous) jniLoadFile(path);
        ready();
        await Promise.all([first, second]);
        expect(new JniMethod(owner, 'Create', '()I').call(null)).toBe(synchronous ? 1 : 2);
        await loader.invoke(null, [null, path]);
        expect(count).toBe(1);
    }
});

test('jagdx handle commands link to the existing natives and distinguish addresses from COM handles', () => {
    for (const op of renderOps) expect(typeof jagdxNative(op.owner, op.name, op.descriptor)).toBe('function');
    const fields = (name: string) => renderOps.find(op => op.name === name)!.fields;
    expect(fields('SetVertexShaderConstantF')).toEqual(['J', 'I', 'A', 'I']);
    expect(fields('SetStreamSource')).toEqual(['J', 'I', 'J', 'I', 'I']);
    expect(fields('CreateVertexDeclaration')).toEqual(['J', 'A']);
    expect(typeof jagdxNative('jagdx/IDirect3DDevice', 'SetStreamSource', '(ILjagdx/IDirect3DVertexBuffer;II)I')).toBe('function');
});

test('jagdx encodes every native layout at the positions consumed by worker replay', () => {
    const ring = new RenderRing(), writer = new RenderWriter(ring);
    const payload = Uint8Array.of(0xff, 0, 7);
    const indirect = { valueOf() { throw new Error('payload argument coerced to a word'); } };
    for (const op of renderOps) {
        const args = op.fields.map((field, i) => {
            switch (field) {
                case 'J': return 0x40000000n + BigInt(i);
                case 'I': return -127 - i;
                case 'Z': return true;
                case 'F': return -0.25 - i;
                default: return indirect;
            }
        });
        writer.send(op, 0, [null, ...args], payload);
    }
    writer.flush();
    let calls = 0;
    ring.drain((code, at) => {
        const op = renderOps[calls++];
        expect(code).toBe(op.code);
        for (const [i, field] of op.fields.entries()) {
            const slot = at + 4 + i;
            if (field === 'J') expect(ring.words[slot]).toBe(0x40000000 + i);
            if (field === 'I') expect(ring.words[slot]).toBe(-127 - i);
            if (field === 'Z') expect(ring.words[slot]).toBe(1);
            if (field === 'F') expect(ring.floats[slot]).toBe(-0.25 - i);
        }
        const start = (at + 4 + op.fields.length) * 4;
        expect(ring.bytes.subarray(start, start + payload.length)).toEqual(payload);
        return false;
    });
    expect(calls).toBe(renderOps.length);
});

test('jagdx inline replay forwards signed scalars and translates each COM handle at execution time', () => {
    const ring = new RenderRing();
    const writer = new RenderWriter(ring);
    const names = ['SetIndices', 'SetTexture', 'SetStreamSource', 'SetRenderState', 'SetSamplerState', 'SetScissorRect', 'DrawIndexedPrimitive'];
    const ops = names.map(name => renderOps.find(op => op.name === name)!);
    const table = jagdxBindings['jagdx/IDirect3DDevice'].natives;
    const natives = ops.map(op => spyOn(table, op.name + op.descriptor).mockReturnValue(0));
    try {
        const replay = new RenderReplay(ring, new SharedArrayBuffer(64));
        const expected = ops.map(op => op.fields.map((field, i) => field !== 'J' ? -65538 - i : i === 0 ? 131n : 711n));
        for (const op of ops) {
            const args = op.fields.map((field, i) => field !== 'J' ? -65538 - i : i === 0 ? 10n : 50n);
            writer.send(op, 0, [null, ...args]);
        }
        // A null texture unbinds the stage. Unmapped wire handles also resolve to 0n.
        writer.send(ops[1], 0, [null, 10n, 3, 0n]);
        writer.send(ops[1], 0, [null, 10n, 4, 120n]);
        writer.flush();
        replay['handles'].set(10, 131n);
        replay['handles'].set(50, 711n);
        ring.drain(replay.consume);
        for (let i = 0; i < ops.length; i++) {
            expect(natives[i].mock.calls[0]).toEqual([null, ...expected[i]]);
        }
        expect(natives[1].mock.calls.slice(1)).toEqual([[null, 131n, 3, 0n], [null, 131n, 4, 0n]]);
    } finally {
        for (const native of natives) {
            native.mockRestore();
        }
    }
});

test('both jagdx shader constant ABIs snapshot the same register bits before worker replay', () => {
    const ring = new RenderRing(new SharedArrayBuffer(1024 + 512));
    const writer = new RenderWriter(ring), reply = new SharedArrayBuffer(64);
    const replay = new RenderReplay(ring, reply);
    ring.waitFor = ready => { if (!ready()) ring.drain(replay.consume); expect(ready()).toBe(true); };
    const client = new RenderClient({} as Worker, writer, reply);
    const handle = client['reserve']({ kind: 'object' });
    const calls: { pixel: boolean; start: number; count: number; words: number[] }[] = [];
    const device = {
        refs: 1,
        /** IDirect3DDevice9::Set{Vertex,Pixel}ShaderConstantF consumes the supplied float registers immediately. */
        setShaderConstants(pixel: boolean, start: number, values: Float32Array, count: number) {
            calls.push({ pixel, start, count, words: Array.from(new Uint32Array(values.buffer, values.byteOffset, values.length)) });
            return 0;
        },
    };
    const local = createPeer(device);
    replay['handles'].set(Number(handle), local);
    const natives = client.bindings()['jagdx/IDirect3DDevice'].natives;
    const vertex = natives['SetVertexShaderConstantF(JIJI)I'], pixel = natives['SetPixelShaderConstantF(JI[FI)I'];
    const source = Uint32Array.of(0x80000000, 0x7f800001, 0xffc01234, 0x3f800000);
    const many = Uint32Array.from({ length: 64 }, (_, i) => 0x3f000000 + i);
    const base = memory.allocate(17);
    try {
        // A compatible native block can start at an unaligned address. Its bounds still apply after a cached scalar store.
        memory.scalarView(Number(base), 4).setUint32(Number(base), 0, true);
        memory.view(base + 1n, 16).set(new Uint8Array(source.buffer));
        expect(vertex(null, handle, 254, base + 1n, 1)).toBe(0);
        expect(vertex(null, handle, 254, base + 2n, 1)).toBe(D3DERR_INVALIDCALL);
        expect(vertex(null, handle, 256, base, 1)).toBe(D3DERR_INVALIDCALL);
        memory.free(base);
        expect(vertex(null, handle, 0, base, 1)).toBe(D3DERR_INVALIDCALL);

        const floats = new Float32Array(source.buffer, 4, 2);
        expect(pixel(null, handle, 31, floats, 1)).toBe(0);
        expect(pixel(null, handle, 32, floats, 0)).toBe(0);
        expect(pixel(null, handle, 32, floats, 1)).toBe(D3DERR_INVALIDCALL);
        expect(pixel(null, handle, 0, null, 0)).toBe(D3DERR_INVALIDCALL);
        const expected = [
            { pixel: false, start: 254, count: 1, words: Array.from(source) },
            { pixel: true, start: 31, count: 1, words: Array.from(source.subarray(1, 3)) },
            { pixel: true, start: 32, count: 0, words: [] },
            { pixel: true, start: 0, count: 16, words: Array.from(many) },
        ];
        source.fill(0);
        expect(pixel(null, handle, 0, new Float32Array(many.buffer), 16)).toBe(0);
        many.fill(0);
        writer.flush();
        ring.drain(replay.consume);
        expect(calls).toEqual(expected);
    } finally {
        memory.free(base);
        release(local);
    }
});

test('jagdx skips identical device bindings and preserves draws, uploads and binding lifetimes', () => {
    const ring = new RenderRing();
    const writer = new RenderWriter(ring);
    const op = (name: string) => renderOps.find(o => o.name === name)!;
    const call = (name: string, ...args: Array<number | bigint>) => writer.send(op(name), 0, [null, ...args]);
    const recorded = (): string[] => {
        const names: string[] = [];
        writer.flush();
        ring.drain(code => {
            names.push(renderOps.find(o => o.code === code)?.name ?? 'forget');
            return false;
        });
        return names;
    };
    const device = 41n, buffer = 42n;
    const stream = (slot: number, offset: number, stride: number, handle = buffer) =>
        call('SetStreamSource', device, slot, handle, offset, stride);
    stream(0, 0, 12);
    stream(1, 0, 12);
    stream(0, 0, 12);
    stream(0, 4, 12);
    stream(0, 4, 16);
    stream(0, 4, 16, 44n);
    stream(0, 4, 16);
    stream(1, 0, 12);
    expect(recorded()).toEqual(Array(6).fill('SetStreamSource'));

    call('SetTexture', device, 0, buffer);
    call('SetTexture', device, 15, buffer);
    call('SetTexture', device, 0, buffer);
    stream(1, 0, 12);
    call('SetTexture', device, 15, 0n);
    call('SetTexture', device, 0, buffer);
    expect(recorded()).toEqual(['SetTexture', 'SetTexture', 'SetTexture']);

    const bindings = ['SetIndices', 'SetVertexDeclaration', 'SetVertexShader', 'SetPixelShader'];
    for (const name of bindings) call(name, device, buffer);
    call('DrawIndexedPrimitive', device, 4, 0, 0, 3, 0, 1);
    writer.send(op('Upload'), 0, [null, buffer, 0, 4, 0, 0n], Uint8Array.of(1, 2, 3, 4));
    for (const name of bindings) call(name, device, buffer);
    call('DrawIndexedPrimitive', device, 4, 0, 0, 3, 0, 1);
    expect(recorded()).toEqual([...bindings, 'DrawIndexedPrimitive', 'Upload', 'DrawIndexedPrimitive']);

    call('SetFVF', device, 2);
    call('SetVertexDeclaration', device, buffer);
    expect(recorded()).toEqual(['SetFVF', 'SetVertexDeclaration']);

    call('SetVertexShader', 43n, buffer);
    call('SetVertexShader', device, buffer);
    expect(recorded()).toEqual(['SetVertexShader', 'SetVertexShader']);

    call('Reset', device, 0n);
    call('SetVertexShader', device, buffer);
    call('SetTexture', device, 15, 0n);
    writer.forget(Number(buffer));
    call('SetVertexShader', device, buffer);
    call('SetTexture', device, 15, 0n);
    expect(recorded()).toEqual(['Reset', 'SetVertexShader', 'SetTexture', 'forget', 'SetVertexShader', 'SetTexture']);

    writer.send(op('CreateVertexShader'), Number(buffer), [null, device, 0]);
    call('SetVertexShader', device, buffer);
    call('SetVertexShader', device, 0n);
    call('SetVertexShader', device, 0n);
    expect(recorded()).toEqual(['CreateVertexShader', 'SetVertexShader', 'SetVertexShader']);
});

test('COM mirrors preserve buffer lifetimes, readonly locks and held surfaces across Reset', () => {
    const ring = new RenderRing();
    const writer = new RenderWriter(ring);
    const overlay = spyOn(gpu, 'renderWorkerOverlay').mockReturnValue({
        isDisplayable: () => true, getWidth: () => 64, getHeight: () => 32,
        getSize: () => ({ width: 64, height: 32 }),
        transfer(report: (...n: number[]) => void) { report(64, 32, 96, 48); return {}; },
        identifyWorker(backend: RenderBackend, attached: RenderRing) { expect(backend).toBe(RenderBackend.DirectX); expect(attached).toBe(ring); },
        dispose() {},
    } as unknown as gpu.BrowserGlCanvas);
    const worker = { postMessage(m: { ack: Int32Array }) { Atomics.store(m.ack, 0, 1); } } as Worker;
    const bindings = new RenderClient(worker, writer, new SharedArrayBuffer(64)).bindings();
    const call = (owner: string, method: string, ...args: unknown[]) => bindings['jagdx/' + owner].natives[method](null, ...args);
    const release = (h: unknown) => call('IUnknown', 'Release(J)I', h);
    const dst = memory.allocate(8);
    try {
        const device = call('IDirect3D', deviceContextSignature, 0n, 0, 0, {}, 0, null);
        const dc = (method: string, ...args: unknown[]) => call('IDirect3DDevice', method, device, ...args);
        const buf = dc('CreateVertexBuffer(JIIII)J', 8, 0, 0, 0);
        const vb = (method: string, ...args: unknown[]) => call('IDirect3DVertexBuffer', method, buf, ...args);
        const base = vb('Lock(JIII)J', 0, 0, 0) as bigint;
        memory.view(base, 8).set([1, 2, 3, 4, 5, 6, 7, 8]);
        expect(vb('Lock(JIII)J', 0, 1, 0)).toBe(0n);
        vb('Unlock(J)V');
        const readonly = vb('Lock(JIII)J', 2, 2, D3DLOCK_READONLY) as bigint;
        memory.view(readonly, 2).fill(99);
        vb('Unlock(J)V');
        expect(vb('Download(JIIIJ)I', 0, 8, 0, dst)).toBe(0);
        expect(Array.from(memory.view(dst, 8))).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
        expect(vb('Upload(JIIIJ)I', 7, 2, 0, dst)).toBe(D3DERR_INVALIDCALL);
        expect(call('IUnknown', 'AddRef(J)I', buf)).toBe(2);
        expect(release(buf)).toBe(1);
        expect(memory.owns(Number(base), 8)).toBe(true);
        expect(release(buf)).toBe(0);
        expect(memory.owns(Number(base), 8)).toBe(false);

        const indices = dc('CreateIndexBuffer(JIIII)J', 6, 0, 101, 0);
        const draw = 'DrawIndexedPrimitive(JIIIIII)I', explicit = 'DrawIndexedPrimitiveIB(JJIIIIII)I';
        expect(dc(draw, 4, 0, 0, 3, 0, 1)).toBe(D3DERR_INVALIDCALL);
        expect(dc(explicit, indices, 4, 0, 0, 3, 0, 1)).toBe(0);
        expect(dc(explicit, indices, 4, 0, 0, 3, -1, 1)).toBe(D3DERR_INVALIDCALL);
        expect(dc('SetIndices(JJ)I', indices)).toBe(0);
        expect(dc(draw, 4, 0, 0, 3, 0, 1)).toBe(0);
        expect(release(indices)).toBe(0);
        expect(dc(draw, 4, 0, 0, 3, 0, 1)).toBe(D3DERR_INVALIDCALL);
        expect(dc(explicit, indices, 4, 0, 0, 3, 0, 1)).toBe(D3DERR_INVALIDCALL);

        const old = dc('GetBackBuffer(JIII)J', 0, 0, 0);
        expect(dc('CreateRenderTarget(JIIIIIZ)J', 8, 8, 28, 0, 0, false)).toBe(0n);
        const target = dc('CreateRenderTarget(JIIIIIZ)J', 8, 8, 21, 0, 0, false);
        expect(dc('StretchRect(JJIIIIJIIIII)I', target, 0, 0, 8, 8, target, 0, 0, 8, 8, 1)).toBe(D3DERR_INVALIDCALL);
        expect(dc('SetRenderTarget(JIJ)I', 0, target)).toBe(0);
        expect(release(target)).toBe(1);
        expect(dc('GetRenderTarget(JI)J', 0)).toBe(target);
        expect(dc('Reset(JLjagdx/D3DPRESENT_PARAMETERS;)I', null)).toBe(0);
        const current = dc('GetRenderTarget(JI)J', 0);
        expect(current).not.toBe(old);
        expect(dc('SetRenderTarget(JIJ)I', 0, old)).toBe(0);
        expect(release(old)).toBe(1);
        expect(release(target)).toBe(0);
        release(current);
        dc('Destroy(J)V');
        expect(call('IUnknown', 'AddRef(J)I', old)).toBe(0);
    } finally {
        overlay.mockRestore();
        memory.free(dst);
    }
});

test('jagdx peer devices submit to the worker, retain output peers on failure and copy screenshot rows into the original PixelBuffer', () => {
    class Reference {
        peer = 0n;
        /** jaclib.PeerReference.setPeer releases the previous native object before replacing its name. */
        setPeer(h: bigint) {
            release(this.peer);
            this.peer = h;
        }
    }
    class Peer {
        reference = new Reference();
    }
    registerJniClass(Reference, 'test/DxReference', { fields: { 'peer:J': 'peer' }, methods: { 'setPeer(J)V': 'setPeer' } });
    registerJniClass(Peer, 'test/DxPeer', { fields: { 'reference:Ljaclib/peer/PeerReference;': 'reference' } });
    const ring = new RenderRing(), writer = new RenderWriter(ring), reply = new SharedArrayBuffer(64);
    const worker = { postMessage(m: { ack: Int32Array }) { Atomics.store(m.ack, 0, 1); } } as Worker;
    const overlay = spyOn(gpu, 'renderWorkerOverlay').mockReturnValue({
        isDisplayable: () => true, getWidth: () => 8, getHeight: () => 8,
        transfer(report: (...n: number[]) => void) { report(8, 8, 8, 8); return {}; },
        identifyWorker() {}, dispose() {},
    } as unknown as gpu.BrowserGlCanvas);
    const bindings = new RenderClient(worker, writer, reply).bindings();
    const call = (owner: string, sig: string, peer: Peer, ...args: unknown[]) => bindings['jagdx/' + owner].natives[sig](peer, ...args);
    const device = new Peer(), local = new Peer(), vb = new Peer(), geometry = new Peer(), back = new Peer(), surface = new Peer(), pixels = new Peer(), chain = new Peer();
    const commands: string[] = [];
    const consume = (code: number, at: number) => {
        const op = renderOps[code - 4];
        if (!op) return false;
        commands.push(op.name);
        if (op.download) {
            const size = ring.words[at + 3], pitch = ring.words[at + 4 + 5];
            expect([size, pitch]).toEqual([28, 20]);
            const bytes = new Uint8Array(reply);
            bytes.fill(1, 0, 8);
            bytes.fill(2, pitch, pitch + 8);
            Atomics.store(ring.control, Control.Result, 0);
            Atomics.store(ring.control, Control.ReplyDone, 1);
        }
        return op.name === 'Present';
    };
    ring.waitFor = ready => { if (!ready()) ring.drain(consume); expect(ready()).toBe(true); };
    const dc = (sig: string, ...args: unknown[]) => call('IDirect3DDevice', sig, device, ...args);
    try {
        expect(call('IDirect3D', peerDeviceSignature, new Peer(), 0, 1, {}, 0, null, device)).toBe(0);
        // The three CreateSurface peer natives allocate ordinary CPU or depth placeholders. Every other device call has a worker binding.
        for (const [sig, localNative] of Object.entries(jagdxBindings['jagdx/IDirect3DDevice'].natives)) {
            if (sig.includes('(J') || /^_Create(OffscreenPlainSurface|RenderTarget|DepthStencilSurface)\(/.test(sig)) continue;
            expect(bindings['jagdx/IDirect3DDevice'].natives[sig]).not.toBe(localNative);
        }
        const pageDevice = { refs: 1, setRenderState: (_state: number, value: number) => value };
        attachPeer(local, pageDevice);
        expect(call('IDirect3DDevice', 'SetRenderState(II)I', local, 0, 7)).toBe(7);
        const create = '_CreateVertexBuffer(IIIILjagdx/IDirect3DVertexBuffer;)I';
        expect(dc(create, 8, 0, 0, 0, vb)).toBe(0);
        const before = vb.reference.peer;
        expect(dc(create, 0, 0, 0, 0, vb)).toBe(D3DERR_INVALIDCALL);
        expect(vb.reference.peer).toBe(before);
        call('GeometryBuffer', 'init()V', geometry);
        expect(call('IDirect3DVertexBuffer', 'Lock(IIILjagdx/GeometryBuffer;)I', vb, 0, 0, 0, geometry)).toBe(0);
        const lock = nativeOf<LockBufferStruct>(geometry)!;
        expect(lock.size).toBe(8);
        const oldAddress = Number(lock.address);
        expect(dc(create, 16, 0, 0, 0, vb)).toBe(0);
        expect(memory.owns(oldAddress, 8)).toBe(false);
        expect(call('IDirect3DVertexBuffer', 'Unlock()I', vb)).toBe(D3DERR_INVALIDCALL);

        expect(dc('_GetBackBuffer(IIILjagdx/IDirect3DSurface;)I', 3, 2, 1, back)).toBe(0);
        expect(dc('_CreateOffscreenPlainSurface(IIIILjagdx/IDirect3DSurface;)I', 5, 4, 21, 2, surface)).toBe(0);
        call('PixelBuffer', 'init()V', pixels);
        expect(call('IDirect3DSurface', 'LockRect(IIIIILjagdx/PixelBuffer;)I', surface, 0, 0, 5, 4, 0, pixels)).toBe(0);
        const frame = nativeOf<LockBufferStruct>(pixels)!;
        memory.view(frame.address, frame.size).fill(99);
        expect(dc('StretchRect(Ljagdx/IDirect3DSurface;IIIILjagdx/IDirect3DSurface;IIIII)I', back, 3, 3, 2, 2, surface, 1, 1, 2, 2, 0)).toBe(0);
        const result = new Uint8Array(80).fill(99);
        result.fill(1, 24, 32);
        result.fill(2, 44, 52);
        expect(memory.view(frame.address, frame.size)).toEqual(result);
        expect([frame.rowPitch, frame.slicePitch]).toEqual([20, 0]);
        expect(commands).toContain('Release');

        // 647 only counts failures once its chain has been released by the Reset path.
        expect(dc('_GetSwapChain(ILjagdx/IDirect3DSwapChain;)I', 0, chain)).toBe(D3D_OK);
        Atomics.store(ring.control, Control.Lost, 1);
        expect(call('IDirect3DSwapChain', 'Present(I)I', chain, 0)).toBe(E_FAIL);
        expect(dc('TestCooperativeLevel()I')).toBe(D3DERR_DEVICENOTRESET);
        chain.reference.setPeer(0n);
        expect(dc('Reset(Ljagdx/D3DPRESENT_PARAMETERS;)I', null)).toBe(D3DERR_DEVICELOST);
    } finally {
        for (const peer of [local, pixels, surface, back, geometry, vb, chain, device]) peer.reference.setPeer(0n);
        writer.flush();
        ring.drain(consume);
        overlay.mockRestore();
    }
});

test('DX GeometryBuffer unlocks send the written range and preserve raw pointer, readonly and discard semantics', () => {
    const ring = new RenderRing(), writer = new RenderWriter(ring);
    const worker = { postMessage(m: { ack: Int32Array }) { Atomics.store(m.ack, 0, 1); } } as Worker;
    const overlay = spyOn(gpu, 'renderWorkerOverlay').mockReturnValue({
        isDisplayable: () => true, getWidth: () => 8, getHeight: () => 8,
        transfer(report: (...n: number[]) => void) { report(8, 8, 8, 8); return {}; },
        identifyWorker() {}, dispose() {},
    } as unknown as gpu.BrowserGlCanvas);
    const client = new RenderClient(worker, writer, new SharedArrayBuffer(64)), binding = client.bindings();
    const device = client.createDevice({}, null), size = 256 * 1024;
    const create = binding['jagdx/IDirect3DDevice'].natives['CreateIndexBuffer(JIIII)J'];
    const buffer = create(null, device, size, D3DUSAGE_DYNAMIC, 101, 0) as bigint;
    const other = create(null, device, 16, 0, 101, 0) as bigint;
    const ib = binding['jagdx/IDirect3DIndexBuffer'].natives;
    const geometry = new LockBufferStruct(), peer = createPeer(geometry);
    const gb = binding['jagdx/GeometryBuffer'].natives;
    const initial = memory.allocate(size), replayed = new Uint8Array(size);
    const drain = () => {
        const spans: number[][] = [];
        writer.flush();
        ring.drain((code, at) => {
            const op = renderOps[code - 4];
            if (op?.geometryUpload) {
                const length = ring.words[at + 3], offset = ring.words[at + 5], start = (at + 4 + op.fields.length) * 4;
                expect(ring.words[at + 6]).toBe(length);
                spans.push([offset, length]);
                replayed.set(ring.bytes.subarray(start, start + length), offset);
            }
            return false;
        });
        return spans;
    };
    try {
        memory.view(initial, size).fill(33);
        expect(ib['Upload(JIIIJ)I'](null, buffer, 0, size, 0, initial)).toBe(0);
        expect(drain()).toEqual([[0, size]]);
        expect(client.lockPeerBuffer(buffer, 0, size, D3DLOCK_DISCARD, geometry)).toBe(0);
        const bytes = Int8Array.of(1, 2, 3, 4, 5);
        gb['putub([BIII)V'](peer, bytes, 1, 12, 2);
        gb['putub([BIII)V'](peer, bytes, 2, 20, 3);
        ib['Unlock(J)V'](null, buffer);
        bytes.fill(99);
        expect(drain()).toEqual([[12, 11]]);
        expect([...replayed.slice(11, 24)]).toEqual([33, 2, 3, 33, 33, 33, 33, 33, 33, 3, 4, 5, 33]);
        expect(client.lockPeerBuffer(buffer, 32, 16, 0, geometry)).toBe(0);
        gb['putub([BIII)V'](peer, bytes, 0, 5, 1);
        ib['Unlock(J)V'](null, buffer);
        expect(drain()).toEqual([[37, 1]]);
        expect(replayed[37]).toBe(99);
        expect(client.lockPeerBuffer(buffer, 0, size, D3DLOCK_READONLY, geometry)).toBe(0);
        memory.view(gb['getAddress()J'](peer) as bigint, 4).fill(18);
        ib['Unlock(J)V'](null, buffer);
        expect(client.lockPeerBuffer(buffer, 0, size, D3DLOCK_DISCARD, geometry)).toBe(0);
        ib['Unlock(J)V'](null, buffer);
        expect(drain()).toEqual([]);
        expect(replayed[0]).toBe(33);

        expect(client.lockPeerBuffer(buffer, 0, size, 0, geometry)).toBe(0);
        const raw = gb['getAddress()J'](peer) as bigint;
        memory.view(raw + 4099n, 1)[0] = 72;
        ib['Unlock(J)V'](null, buffer);
        expect(drain()).toEqual([[0, size]]);
        expect(replayed[4099]).toBe(72);
        expect(client.lockPeerBuffer(buffer, 4096, 16, 0, geometry)).toBe(0);
        memory.view(raw + 4103n, 1)[0] = 81;
        ib['Unlock(J)V'](null, buffer);
        expect(drain()).toEqual([[4096, 16]]);
        expect(replayed[4103]).toBe(81);

        expect(ib['Upload(JIIIJ)I'](null, other, 0, 16, 0, initial)).toBe(0);
        drain();
        expect(client.lockPeerBuffer(other, 3, 8, D3DLOCK_DISCARD, geometry)).toBe(0);
        ib['Unlock(J)V'](null, other);
        expect(drain()).toEqual([[3, 8]]);
        expect([...replayed.slice(2, 12)]).toEqual([33, 0, 0, 0, 0, 0, 0, 0, 0, 33]);
    } finally {
        for (const handle of [other, buffer, device]) binding['jagdx/IUnknown'].natives['Release(J)I'](null, handle);
        release(peer);
        memory.free(initial);
        overlay.mockRestore();
    }
});

test('jagdx batches draws across Java awaits and publishes the tail when the browser gets a turn', async () => {
    const ring = new RenderRing();
    const writer = new RenderWriter(ring);
    const state = renderOps.find(op => op.name === 'SetRenderStatef')!;
    let publications = 0, published = 0;
    for (let i = 0; i < 700; i++) {
        writer.send(state, 0, [null, 1n, 42, -1.5]);
        await Promise.resolve();
        const write = Atomics.load(ring.control, Control.Write);
        if (write !== published) publications++;
        published = write;
    }
    expect(publications).toBe(1);
    await new Promise<void>(resolve => onNextBrowserTurn(resolve));
    let commands = 0;
    ring.drain(code => { expect(code).toBe(state.code); commands++; return false; });
    expect(commands).toBe(700);
});

test('callbacks registered during a browser turn run on the following turn', async () => {
    const seen: string[] = [];
    const nested = new Promise<void>(resolve => {
        onNextBrowserTurn(() => {
            seen.push('first');
            onNextBrowserTurn(() => {
                seen.push('nested');
                resolve();
            });
        });
    });
    onNextBrowserTurn(() => {
        seen.push('second');
    });
    await new Promise<void>(resolve => onNextBrowserTurn(resolve));
    expect(seen).toEqual(['first', 'second']);
    await nested;
    expect(seen).toEqual(['first', 'second', 'nested']);
});

test('the jagdx FIFO snapshots uploads, handles wrap and oversized records, and fences Present at two frames', async () => {
    const ring = new RenderRing(new SharedArrayBuffer(1024 + 256));
    const writer = new RenderWriter(ring);
    const upload = renderOps.find(op => op.owner === 'jagdx/IDirect3DTexture' && op.name === 'Upload')!;
    const state = renderOps.find(op => op.name === 'SetRenderStatef')!;
    const present = renderOps.find(op => op.name === 'Present')!;
    const consumed: number[] = [], snapshots: number[][] = [];
    let chunks: Uint8Array | undefined;
    const drain = () => ring.drain((code, at) => {
        const size = ring.words[at + 3];
        if (code === PAYLOAD_CHUNK) {
            const total = ring.words[at + 2], offset = size;
            if (!offset) chunks = new Uint8Array(total);
            const start = (at + 4) * 4;
            chunks!.set(ring.bytes.subarray(start, start + Math.min(ring.inlineLimit, total - offset)), offset);
        } else {
            consumed.push(code);
            if (code === upload.code) {
                const start = (at + 4 + upload.fields.length) * 4;
                snapshots.push(Array.from(chunks ?? ring.bytes.subarray(start, start + size)));
                chunks = undefined;
            }
            if (code === state.code) expect(ring.floats[at + 6]).toBe(-1.5);
        }
        return code === present.code;
    });
    // Let the simulated consumer run precisely when a full FIFO or the frame fence would make the producer wait.
    ring.waitFor = ready => { while (!ready()) drain(); };
    const a = [null, 0x40000001n, 0, 0, 0, 1, 1, 0, 0, 0xdeadbeefn];
    const small = Uint8Array.of(255, 0, 128, 7);
    writer.send(upload, 0, a, small);
    small.fill(3);
    const big = Uint8Array.from({ length: 699 }, (_, i) => i % 251);
    writer.send(upload, 0, a, big);
    big.fill(1);
    for (let i = 0; i < 37; i++) writer.send(state, 0, [null, 0x40000001n, 42, -1.5]);
    for (let i = 0; i < 3; i++) writer.present(present, [null, 0x40000002n, 0]);
    expect(Atomics.load(ring.control, Control.Presented)).toBe(1);
    writer.send(state, 0, [null, 0x40000001n, 42, -1.5]);
    await new Promise<void>(resolve => onNextBrowserTurn(resolve));
    while (Atomics.load(ring.control, Control.Read) !== Atomics.load(ring.control, Control.Write)) drain();
    expect(snapshots).toEqual([[255, 0, 128, 7], Array.from({ length: 699 }, (_, i) => i % 251)]);
    expect(consumed).toEqual([upload.code, upload.code, ...Array(37).fill(state.code), ...Array(3).fill(present.code), state.code]);
});

test('permanent worker GPU loss frees peers, completes queued replies and lets 742 count failures', async () => {
    const ring = new RenderRing();
    const writer = new RenderWriter(ring);
    const overlay = spyOn(gpu, 'renderWorkerOverlay').mockReturnValue({
        isDisplayable: () => true, getWidth: () => 64, getHeight: () => 32,
        getSize: () => ({ width: 64, height: 32 }),
        transfer(report: (...n: number[]) => void) { report(64, 32, 64, 32); return {}; },
        identifyWorker() {},
        dispose() {},
    } as unknown as gpu.BrowserGlCanvas);
    const worker = { postMessage(m: { ack: Int32Array }) { Atomics.store(m.ack, 0, 1); } } as Worker;
    const client = new RenderClient(worker, writer, new SharedArrayBuffer(64));
    const bindings = client.bindings();
    const call = (owner: string, method: string, ...args: unknown[]) => bindings['jagdx/' + owner].natives[method](null, ...args);
    const state = renderOps.find(op => op.name === 'SetRenderState')!;
    const native = spyOn(jagdxBindings['jagdx/IDirect3DDevice'].natives, state.name + state.descriptor).mockReturnValue(0);
    try {
        let drop!: () => void;
        const lost = new Promise(resolve => { drop = () => resolve({ reason: 'unknown', message: 'GPU process exited' }); });
        gpu.GpuDevice.install({ lost } as GPUDevice);
        const replay = new RenderReplay(ring, new SharedArrayBuffer(64));
        const device = call('IDirect3D', deviceContextSignature, 0n, 0, 0, {}, 0, null);
        const dc = (method: string, ...args: unknown[]) => call('IDirect3DDevice', method, device, ...args);
        const query = dc('CreateEventQuery(J)J');
        expect(call('IUnknown', 'AddRef(J)I', query)).toBe(2);
        writer.flush();
        ring.drain(replay.consume);
        const local = replay['handles'].get(Number(query))!;
        expect(nativeOf(local)?.refs).toBe(2);
        const scratch = replay['transferAddress'](64);
        const chain = dc('GetSwapChain(JI)J', 0);
        expect(dc('TestCooperativeLevel(J)I')).toBe(D3D_OK);
        expect(call('IDirect3DSwapChain', 'Present(JI)I', chain, 0)).toBe(D3D_OK);
        dc('SetRenderState(JII)I', 7, 1);
        writer.send(renderOps.find(op => op.download)!, 0, [null, 0n, 0, 4, 0, 0n], undefined, 4);
        writer.flush();
        drop();
        await Promise.resolve();
        expect(Atomics.load(ring.control, Control.Lost)).toBe(1);
        expect(nativeOf(local)).toBeNull();
        expect(memory.owns(Number(scratch), 64)).toBe(false);
        expect(client.createDevice({}, null)).toBe(0n);
        expect(call('IUnknown', 'Release(J)I', query)).toBe(1);
        expect(call('IUnknown', 'Release(J)I', query)).toBe(0);
        writer.flush();
        while (ring.drain(replay.consume));
        expect(replay['handles'].size).toBe(0);
        expect(Atomics.load(ring.control, Control.Presented)).toBe(1);
        expect(Atomics.load(ring.control, Control.ReplyDone)).toBe(1);
        expect(Atomics.load(ring.control, Control.Result)).toBe(D3DERR_DEVICELOST);
        expect(native).not.toHaveBeenCalled();
        expect(() => ring.check()).not.toThrow();
        // 742 only counts errors other than DEVICELOST. A resize checks cooperative level before Reset.
        for (let frame = 0; frame <= 50; frame++) {
            expect(call('IDirect3DSwapChain', 'Present(JI)I', chain, 0)).toBe(E_FAIL);
        }
        expect(dc('TestCooperativeLevel(J)I')).toBe(D3DERR_DEVICELOST);
        expect(dc('Reset(JLjagdx/D3DPRESENT_PARAMETERS;)I', null)).toBe(D3DERR_DEVICELOST);
    } finally {
        native.mockRestore();
        overlay.mockRestore();
        gpu.GpuDevice.uninstall();
    }
});

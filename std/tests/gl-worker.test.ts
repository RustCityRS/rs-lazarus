import { RenderBackend, RenderCommand } from '../src/gpu/worker/connection';
import { expect, test } from 'bun:test';
import { FALLBACK_CAPS_PROFILE } from '../src/gpu/CapsProfile';
import { GLX as E } from '../src/gpu/GlEnums';
import { GLContext } from '../src/gpu/GlTypes';
import WebGpuGL from '../src/gpu/WebGpuGL';
import { queuedGlDriver } from '../src/gpu/gl/render-client';
import { GlReplay } from '../src/gpu/gl/render-worker';
import { GlControl } from '../src/gpu/gl/render-abi';
import { GlCommandWriter } from '../src/gpu/gl/render-codec';
import { Control, RenderRing } from '../src/gpu/worker/ring';
import { exposeRenderWorkerStatus, identifyWorkerSurface } from '../src/gpu/worker/status';
import ByteBuffer from '../src/java/nio/ByteBuffer';
import ByteOrder from '../src/java/nio/ByteOrder';
import { bufferByteView } from '../src/java/nio/BufferBytes';

test('render worker status follows the visible acknowledged surface and its completed presents', () => {
    const win = {} as { readonly lazarusRenderWorker: string };
    const gl = { style: { display: 'none' }, nextElementSibling: null } as unknown as HTMLCanvasElement;
    const dx = { style: { display: 'block' }, nextElementSibling: gl } as unknown as HTMLCanvasElement;
    const canvas = { ownerDocument: { defaultView: win }, nextElementSibling: dx } as unknown as HTMLCanvasElement;
    const ring = new RenderRing();
    exposeRenderWorkerStatus(canvas);
    expect(win.lazarusRenderWorker).toBe('off');
    identifyWorkerSurface(canvas, gl, RenderBackend.OpenGL, ring);
    expect(win.lazarusRenderWorker).toBe('off');
    gl.style.display = 'block';
    Atomics.store(ring.control, Control.Presented, 7);
    expect(win.lazarusRenderWorker).toBe('OpenGL worker (7 frames presented)');
    const second = new RenderRing();
    identifyWorkerSurface(canvas, dx, RenderBackend.DirectX, second);
    expect(win.lazarusRenderWorker).toBe('DirectX worker (0 frames presented)');
    second.fail('worker lost');
    expect(win.lazarusRenderWorker).toBe('DirectX worker failed');
    Object.assign(canvas, { nextElementSibling: null });
    expect(win.lazarusRenderWorker).toBe('off');
});

/** Drives the worker replay when the page needs FIFO space or a synchronous reply, using the real GL driver. */
function renderer() {
    const ring = new RenderRing(new SharedArrayBuffer(1024 + 2048));
    const reply = new SharedArrayBuffer(64 * 1024);
    const workerGl = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    let swaps = 0, destroyed = 0, width = 0;
    const replay = new GlReplay(ring, reply, canvas => ({
        beginWorldDraw() {}, endWorldDraw() {}, setRealized() {},
        swapBuffers() { swaps++; width = canvas.getWidth(); },
        createContext() { return { makeCurrent: () => GLContext.CONTEXT_CURRENT_NEW, release() {}, destroy() { destroyed++; }, getGL: () => workerGl } as GLContext; },
    }));
    const canvas = { width: 40, height: 30, getContext: () => ({ unconfigure() {} }) } as unknown as OffscreenCanvas;
    expect(replay.attach({ t: RenderCommand.Attach, id: 1, canvas, sizes: Int32Array.of(40, 30, 80, 60),
        params: Int32Array.of(4, 0, 1), ack: new Int32Array(new SharedArrayBuffer(4)) })).toBe(true);
    ring.waitFor = ready => { while (!ready()) ring.drain(replay.consume); };
    const writer = new GlCommandWriter(ring, () => reply);
    writer.call(GlControl.CreateContext, 1, [2]);
    writer.call(GlControl.Realize, 1, [true]);
    expect(writer.call(GlControl.MakeCurrent, 2, [], true)).toBe(GLContext.CONTEXT_CURRENT_NEW);
    return { gl: queuedGlDriver(2, writer), workerGl, writer, drain() { writer.flush(); while (ring.drain(replay.consume)) {} },
        display() { return [swaps, width, destroyed]; } };
}

test('the GL FIFO snapshots uploads, returns queries and shader handles, and presents resized drawables in order', () => {
    const { gl, workerGl, writer, drain, display } = renderer();
    const names = Int32Array.of(-2, -3, -4);
    gl.glGenBuffersARB(1, names, 1);
    expect([...names]).toEqual([-2, 1, -4]);
    gl.glBindBufferARB(E.GL_ARRAY_BUFFER, names[1]);
    const data = Uint8Array.from({ length: 7201 }, (_, i) => i * 17);
    const expected = data.slice(15, 7016);
    gl.glBufferDataARBBytes(E.GL_ARRAY_BUFFER, expected.length, data, 15, E.GL_STREAM_DRAW);
    data.fill(0);
    const name = gl.glCreateShaderObjectARB(E.GL_VERTEX_SHADER_ARB);
    expect(typeof name).toBe('bigint');
    expect(workerGl.bufferBytes(1)).toEqual(expected);
    expect(gl.glGetString(E.GL_VENDOR)).toBe(workerGl.glGetString(E.GL_VENDOR));
    gl.glDepthRange(0.25, 0.75);
    const buf = ByteBuffer.allocate(20).order(ByteOrder.BIG_ENDIAN);
    const floats = buf.asFloatBuffer().position(1);
    gl.glGetFloatv(E.GL_DEPTH_RANGE, floats);
    expect([floats.position(), floats.get(0), floats.get(1), floats.get(2), floats.get(3)]).toEqual([1, 0, 0.25, 0.75, 0]);
    gl.glShaderSourceARB(name, 'void main(){broken}');
    gl.glCompileShaderARB(name);
    const logs = new Int8Array(1000).fill(-42), length = Int32Array.of(-7, -8, -9);
    gl.glGetInfoLogARB(name, 20, length, 1, logs, 6);
    expect(length[0]).toBe(-7); expect(length[1]).toBeGreaterThan(0); expect(length[2]).toBe(-9);
    expect(logs[5]).toBe(-42); expect(logs[26]).toBe(-42);
    const short = Float32Array.of(-1, -1);
    expect(() => gl.glGetFloatv(E.GL_DEPTH_RANGE, short, 1)).toThrow(RangeError);
    expect([...short]).toEqual([-1, 0.25]);
    writer.call(GlControl.Present, 1, []);
    writer.resize(1, 99, 81, 198, 162);
    writer.call(GlControl.Present, 1, []);
    writer.call(GlControl.Release, 2, []);
    writer.call(GlControl.Destroy, 2, []);
    writer.call(GlControl.Realize, 1, [false]);
    writer.call(GlControl.DropDrawable, 1, []);
    drain();
    expect(display()).toEqual([2, 99, 1]);
});

test('single GL buffer names follow the local driver across uploads, bulk requests and Java array failures', () => {
    const { gl, workerGl, writer, drain } = renderer();
    const local = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    const issued: number[] = [];
    const generate = workerGl.glGenBuffersARB.bind(workerGl);
    workerGl.glGenBuffersARB = (count, ids, offset) => {
        generate(count, ids, offset);
        if (count > 0 && ids) issued.push(...ids.subarray(offset, offset + count));
    };
    const expected = Int32Array.of(-1, -2, -3);
    const actual = new Int32Array(new SharedArrayBuffer(expected.byteLength));
    actual.set(expected);
    let replies = 0;
    const call = writer.call.bind(writer);
    writer.call = (code, id, args, sync) => {
        if (sync) replies++;
        return call(code, id, args, sync);
    };
    for (let i = 0; i < 40; i++) {
        local.glGenBuffersARB(1, expected, 1);
        gl.glGenBuffersARB(1, actual, 1);
        expect(actual).toEqual(expected);
        gl.glBindBufferARB(E.GL_ARRAY_BUFFER, actual[1]);
        gl.glBufferDataARBBytes(E.GL_ARRAY_BUFFER, 1, Uint8Array.of(i), 0, E.GL_STATIC_DRAW);
        actual[1] = -100;
    }
    expect(replies).toBe(1);
    drain();
    expect(issued).toEqual(Array.from({ length: 40 }, (_, i) => i + 1));
    expect(workerGl.bufferBytes(40)).toEqual(Uint8Array.of(39));

    for (const [count, offset] of [[2, 0], [1, -1], [1, 3], [0, 3], [0, 0], [1, 2]]) {
        actual.set(expected);
        let error: Error | undefined;
        try { local.glGenBuffersARB(count, expected, offset); } catch (cause) { error = cause as Error; }
        if (error) expect(() => gl.glGenBuffersARB(count, actual, offset)).toThrow(error.message);
        else gl.glGenBuffersARB(count, actual, offset);
        expect(actual).toEqual(expected);
    }
    expect(() => local.glGenBuffersARB(1, null, 0)).toThrow(TypeError);
    expect(() => gl.glGenBuffersARB(1, null, 0)).toThrow(TypeError);
    local.glGenBuffersARB(1, expected, 0);
    gl.glGenBuffersARB(1, actual, 0);
    expect(actual).toEqual(expected);
});

test('queued uniform locations follow program links, deferred deletion and GL errors', () => {
    const { gl, workerGl } = renderer();
    const lookup = workerGl.glGetUniformLocationARB.bind(workerGl);
    let queries = 0;
    workerGl.glGetUniformLocationARB = (program, name) => {
        queries++;
        return lookup(program, name);
    };
    const program = gl.glCreateProgramObjectARB();
    const shader = gl.glCreateShaderObjectARB(E.GL_FRAGMENT_SHADER_ARB);
    gl.glShaderSourceARB(shader, 'uniform sampler2D image; void main(){ gl_FragColor = texture2D(image, gl_TexCoord[0].xy); }');
    gl.glCompileShaderARB(shader);
    gl.glAttachObjectARB(program, shader);
    gl.glLinkProgramARB(program);
    const location = gl.glGetUniformLocationARB(program, 'image');
    expect(location).toBeGreaterThanOrEqual(0);
    expect(gl.glGetUniformLocationARB(program, 'image')).toBe(location);
    expect(queries).toBe(1);
    gl.glLinkProgramARB(program);
    expect(gl.glGetUniformLocationARB(program, 'image')).toBe(location);
    expect(queries).toBe(2);
    gl.glUseProgramObjectARB(program);
    gl.glDeleteObjectARB(program);
    expect(gl.glGetUniformLocationARB(program, 'image')).toBe(location);
    gl.glUseProgramObjectARB(0n);
    for (let i = 0; i < 2; i++) {
        expect(gl.glGetUniformLocationARB(program, 'image')).toBe(-1);
        expect(gl.glGetError()).toBe(E.GL_INVALID_OPERATION);
    }
});

test('queued modelview reads retain float bits and follow transforms and display lists', () => {
    const { gl, workerGl } = renderer();
    const values = new Float32Array(20).fill(42);
    const read = workerGl.glGetFloatv.bind(workerGl);
    let queries = 0;
    workerGl.glGetFloatv = ((...args: [number, Float32Array, number]) => {
        queries++;
        read(...args);
    }) as typeof workerGl.glGetFloatv;
    const matrix = new Float32Array(16);
    matrix[0] = matrix[5] = matrix[10] = matrix[15] = 1;
    const bits = new Uint32Array(matrix.buffer);
    bits[12] = 0x7fc12345;
    gl.glLoadMatrixf(matrix, 0);
    gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, values, 1);
    values.fill(42);
    gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, values, 2);
    expect(new Uint32Array(values.buffer).subarray(2, 18)).toEqual(bits);
    expect([values[1], values[18], queries]).toEqual([42, 42, 1]);
    const list = gl.glGenLists(1);
    gl.glNewList(list, E.GL_COMPILE);
    gl.glLoadIdentity();
    gl.glEndList();
    gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, values, 0);
    expect(Number.isNaN(values[12])).toBe(true);
    gl.glCallList(list);
    gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, values, 0);
    expect(values[12]).toBe(0);
    const short = new Float32Array(2).fill(42);
    expect(() => gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, short, 1)).toThrow(RangeError);
    expect(short).toEqual(Float32Array.of(42, 1));
});

test('queued modelview reads match the driver across stacks, transforms and nested display lists', () => {
    const { gl } = renderer();
    const reference = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    const expected = new Float32Array(16);
    const actual = new Float32Array(16);
    const loaded = Float32Array.of(1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 3, 0, 1, 2, 3, 1);
    const list = gl.glGenLists(2);
    expect(list).toBe(reference.glGenLists(2));
    const steps: Array<(driver: typeof gl) => void> = [
        driver => driver.glLoadMatrixf(loaded, 0),
        driver => driver.glPushMatrix(),
        driver => driver.glRotatef(45, 1, 2, 3),
        driver => driver.glScalef(2, 3, 4),
        driver => driver.glMultMatrixf(loaded, 0),
        driver => driver.glTranslatef(3, 2, 1),
        driver => driver.glOrtho(-2, 2, -1, 1, -8, 8),
        driver => driver.glPopMatrix(),
        driver => driver.glMatrixMode(E.GL_PROJECTION),
        driver => driver.glLoadIdentity(),
        driver => driver.glTranslatef(5, 6, 7),
        driver => driver.glMatrixMode(E.GL_TEXTURE),
        driver => driver.glLoadMatrixf(loaded, 0),
        driver => driver.glNewList(list, E.GL_COMPILE),
        driver => driver.glMatrixMode(E.GL_MODELVIEW),
        driver => driver.glTranslatef(6, 5, 4),
        driver => driver.glEndList(),
        driver => driver.glNewList(list + 1, E.GL_COMPILE),
        driver => driver.glCallList(list),
        driver => driver.glEndList(),
        driver => driver.glCallList(list + 1),
        driver => driver.glLoadIdentity(),
    ];
    for (const step of steps) {
        step(reference);
        step(gl);
        reference.glGetFloatv(E.GL_MODELVIEW_MATRIX, expected, 0);
        gl.glGetFloatv(E.GL_MODELVIEW_MATRIX, actual, 0);
        expect(new Uint32Array(actual.buffer)).toEqual(new Uint32Array(expected.buffer));
    }
});

test('GL water parameters snapshot only the four requested floats from each noise-table offset', () => {
    const { gl, workerGl, drain } = renderer();
    const table = Float32Array.from({ length: 32768 }, (_, i) => i - 115.5);
    const seen: number[][] = [];
    const payloads: number[] = [];
    workerGl.glProgramLocalParameter4fvARB = (_target, _index, params, offset?: number) => {
        const values = params as Float32Array;
        payloads.push(values.byteLength);
        seen.push([...values.subarray(offset!, offset! + 4)]);
    };
    const expected: number[][] = [];
    for (let i = 0; i < 64; i++) {
        const offset = 113 + 2 * i;
        expected.push([...table.subarray(offset, offset + 4)]);
        gl.glProgramLocalParameter4fvARB(E.GL_VERTEX_PROGRAM_ARB, i, table, offset);
    }
    table.fill(0);
    drain();
    expect(seen).toEqual(expected);
    expect(payloads.reduce((bytes, size) => bytes + size, 0)).toBe(1024);
});

test('client-memory GL pointers retain their positions and snapshot interleaved vertices at each indexed draw', () => {
    const { gl, workerGl, drain } = renderer();
    const bytes = new Uint8Array(256);
    const buffer = ByteBuffer.wrap(bytes);
    gl.glVertexPointer(3, E.GL_FLOAT, 16, buffer.position(12));
    gl.glColorPointer(4, E.GL_UNSIGNED_BYTE, 16, buffer.position(24));
    gl.glEnableClientState(E.GL_VERTEX_ARRAY);
    gl.glEnableClientState(E.GL_COLOR_ARRAY);
    const calls: number[][] = [];
    workerGl.glDrawElements = () => {
        const v = workerGl.state.vertexArray, c = workerGl.state.colorArray;
        expect(v.client).toBe(c.client);
        const data = bufferByteView(v.client!, 0, v.client!.capacity());
        calls.push([v.clientPosition, c.clientPosition, data[12], data[44], data[56], data[124]]);
    };
    const idx = ByteBuffer.wrap(Uint8Array.of(99, 99, 2, 0, 3, 0)).position(2);
    buffer.position(180);
    bytes.fill(4);
    gl.glDrawElements(E.GL_TRIANGLES, 2, E.GL_UNSIGNED_SHORT, idx);
    bytes.fill(7);
    gl.glDrawElements(E.GL_TRIANGLES, 2, E.GL_UNSIGNED_SHORT, idx);
    bytes.fill(11);
    drain();
    expect(calls).toEqual([[12, 24, 0, 4, 4, 0], [12, 24, 0, 7, 7, 0]]);
    gl.glBindBufferARB(E.GL_ARRAY_BUFFER, 5);
    gl.glVertexPointer(3, E.GL_FLOAT, 16, 8n);
    gl.glColorPointer(4, E.GL_UNSIGNED_BYTE, 16, 20n);
    drain();
    expect(workerGl.state.vertexArray.offset).toBe(8);
    expect(workerGl.state.vertexArray.client).toBeNull();
});

test('GL display lists replay their compiled data without transferring the current vertex array', () => {
    const { gl, workerGl, drain } = renderer();
    const list = gl.glGenLists(1);
    const color = Float32Array.of(0.25, 0.5, 0.75, 1);
    gl.glNewList(list, E.GL_COMPILE);
    gl.glColor4fv(color, 0);
    gl.glEndList();
    color.fill(0);

    const vertices = ByteBuffer.wrap(new Uint8Array(4096).fill(42));
    gl.glVertexPointer(3, E.GL_FLOAT, 12, vertices);
    gl.glEnableClientState(E.GL_VERTEX_ARRAY);
    gl.glCallList(list);
    drain();
    expect([...workerGl.state.currentColor]).toEqual([0.25, 0.5, 0.75, 1]);
    const mirror = workerGl.state.vertexArray.client!;
    expect(bufferByteView(mirror, 0, mirror.capacity())[0]).toBe(0);
});

test('GL vertex storage owns both inline and chunked updates after the command ring is reused', () => {
    const { gl, workerGl, writer, drain } = renderer();
    const bytes = new Uint8Array(4096);
    gl.glVertexPointer(3, E.GL_FLOAT, 12, ByteBuffer.wrap(bytes));
    gl.glEnableClientState(E.GL_VERTEX_ARRAY);
    workerGl.glDrawArrays = () => {};
    bytes.fill(3);
    gl.glDrawArrays(E.GL_TRIANGLES, 0, 3);
    bytes.fill(5);
    gl.glDrawArrays(E.GL_TRIANGLES, 8, 102);
    bytes.fill(9);
    drain();
    writer.ring.bytes.fill(0);

    const expected = new Uint8Array(bytes.length);
    expected.fill(3, 0, 3 * 12);
    expected.fill(5, 8 * 12, (8 + 102) * 12);
    const mirror = workerGl.state.vertexArray.client!;
    expect(bufferByteView(mirror, 0, mirror.capacity())).toEqual(expected);
});

test('indexed GL draws transfer the vertex range used by their part of a static element buffer', () => {
    const { gl, workerGl, writer, drain } = renderer();
    const uploads: [number, number][] = [];
    const call = writer.call.bind(writer);
    writer.call = (code, id, args, sync) => {
        if (code === GlControl.UpdateStorage) uploads.push([args[1] as number, (args[2] as Uint8Array).length]);
        return call(code, id, args, sync);
    };
    const target = E.GL_ELEMENT_ARRAY_BUFFER;
    const names = new Int32Array(1);
    gl.glGenBuffersARB(1, names, 0);
    gl.glBindBufferARB(target, names[0]);
    const indices = new Uint16Array(96).fill(200);
    indices.fill(40, 32, 64);
    indices[34] = 44;
    const payload = new Uint8Array(indices.byteLength + 3);
    payload.set(new Uint8Array(indices.buffer), 3);
    gl.glBufferDataARBBytes(target, indices.byteLength, payload, 3, E.GL_STATIC_DRAW);
    payload.fill(0);

    const vertices = new Uint8Array(4096).fill(7);
    gl.glVertexPointer(3, E.GL_FLOAT, 12, ByteBuffer.wrap(vertices));
    gl.glEnableClientState(E.GL_VERTEX_ARRAY);
    const drawn: number[] = [];
    workerGl.glDrawElements = () => {
        const element = workerGl.bufferBytes(names[0])!;
        const index = new DataView(element.buffer, element.byteOffset).getUint16(34 * 2, true);
        const vertex = workerGl.state.vertexArray.client!;
        drawn.push(bufferByteView(vertex, 0, vertex.capacity())[index * 12]);
    };
    gl.glDrawElements(E.GL_TRIANGLES, 6, E.GL_UNSIGNED_SHORT, 64n);
    drain();
    expect(uploads).toEqual([[40 * 12, 5 * 12]]);
    expect(drawn).toEqual([7]);

    // The same GL name can be changed through the other binding, including a single unaligned byte.
    gl.glBindBufferARB(E.GL_ARRAY_BUFFER, names[0]);
    gl.glBufferSubDataARBBytes(E.GL_ARRAY_BUFFER, 34 * 2 + 1, 1, Uint8Array.of(1), 0);
    vertices.fill(9);
    gl.glDrawElements(E.GL_TRIANGLES, 6, E.GL_UNSIGNED_SHORT, 64n);
    drain();
    expect(drawn).toEqual([7, 9]);
});

test('GL index bounds respect NIO positions and wide indices after a buffer name is reused', () => {
    const { gl, workerGl, drain } = renderer();
    const target = E.GL_ELEMENT_ARRAY_BUFFER;
    gl.glBindBufferARB(target, 11);
    const indices = ByteBuffer.wrap(Uint8Array.of(255, 255, 5, 0, 6, 0, 7, 0)).position(2);
    gl.glBufferDataARB(target, 6, indices, E.GL_STATIC_DRAW);
    const vertices = new Uint8Array(4096).fill(3);
    gl.glVertexPointer(3, E.GL_FLOAT, 12, ByteBuffer.wrap(vertices));
    gl.glEnableClientState(E.GL_VERTEX_ARRAY);
    workerGl.glDrawElements = () => {};
    gl.glDrawElements(E.GL_TRIANGLES, 3, E.GL_UNSIGNED_SHORT, 0n);
    drain();
    const mirror = workerGl.state.vertexArray.client!;
    const actual = bufferByteView(mirror, 0, mirror.capacity());
    const expected = new Uint8Array(vertices.length).fill(3, 5 * 12, 8 * 12);
    expect(actual).toEqual(expected);

    const names = new Int32Array(new SharedArrayBuffer(8));
    names[1] = 11;
    gl.glDeleteBuffersARB(1, names, 1);
    names[1] = 0;
    gl.glBindBufferARB(target, 11);
    const wide = new Uint32Array([1, 2, 250]);
    gl.glBufferDataARBBytes(target, wide.byteLength, new Uint8Array(wide.buffer), 0, E.GL_STATIC_DRAW);
    vertices.fill(9);
    gl.glDrawElements(E.GL_TRIANGLES, 3, E.GL_UNSIGNED_INT, 0n);
    drain();
    expect(actual[250 * 12]).toBe(9);
});

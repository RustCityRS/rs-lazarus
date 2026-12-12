import { expect, spyOn, test } from 'bun:test';
import { FALLBACK_CAPS_PROFILE } from '../src/gpu/CapsProfile';
import { FramebufferObject, RenderbufferObject } from '../src/gpu/FramebufferObject';
import { DIRECT3D_VERTEX_CONSTANT_BASE, direct3DProgram, translateDirect3DShader } from '../src/gpu/dx/Direct3DShader';
import { GLX as GL } from '../src/gpu/GlEnums';
import { GpuDevice, WebGpuContext, WebGpuDrawable, WebGpuDrawableFactory } from '../src/gpu';
import IndexedRenderer from '../src/gpu/IndexedRenderer';
import { GlslProgram, GlslShader } from '../src/gpu/ShaderObjects';
import SurfaceTargets from '../src/gpu/SurfaceTargets';
import { SamplerDimension, PROGRAM_REGISTER_FLOATS } from '../src/gpu/TranslatedProgram';
import WebGpuGL from '../src/gpu/WebGpuGL';
import ByteBuffer from '../src/java/nio/ByteBuffer';
import { JniMethod, jniLoadFile, registerJniClass } from '../src/jvm/jni';
import { JaclibLibrary } from '../src/natives/jaclib';
import { JagdxLibrary } from '../src/natives/jagdx';
import { jagdxNative } from '../src/natives/jagdx/bindings';
import Direct3DDevice from '../src/natives/jagdx/Direct3DDevice';
import { D3DERR_DEVICELOST, D3DERR_DEVICENOTRESET, E_FAIL, SwapChainResource, type DeclarationResource, type LightStruct } from '../src/natives/jagdx/resources';
import * as memory from '../src/natives/memory';
import { createPeer, peerObject, release } from '../src/natives/peers';
import { Unsafe } from '../src/sun/misc/Unsafe';

/** Decode D3D9 instruction tokens through the same translator as the cache shaders. */
function shader(...words: number[]) {
    return translateDirect3DShader(new Uint8Array(Uint32Array.from([...words, 0xffff]).buffer));
}

test('jagdx reports scissor support across the client D3DCAPS layouts', async () => {
    class PeerCaps {
        scissor = 0;
    }
    class HandleCaps {
        pixelVersion = 0;
    }
    class ExtendedHandleCaps extends HandleCaps {
        scissor = 0;
    }
    registerJniClass(PeerCaps, 'jagdx/D3DCAPS', { fields: { 'RasterCaps:I': 'scissor' } });
    registerJniClass(HandleCaps, 'jagdx/D3DCAPS', { fields: { 'PixelShaderVersion:I': 'pixelVersion' } });
    registerJniClass(ExtendedHandleCaps, 'jagdx/D3DCAPS', { fields: { 'RasterCaps:I': 'scissor' } });
    await JagdxLibrary.load();
    jniLoadFile('jagdx.dll');
    const peerQuery = new JniMethod('jagdx/IDirect3D', '_GetDeviceCaps', '(IILjagdx/D3DCAPS;)I');
    const handleQuery = new JniMethod('jagdx/IDirect3D', 'GetDeviceCaps', '(JIILjagdx/D3DCAPS;)I');
    const peer = new PeerCaps();
    const handle = new HandleCaps();
    const extended = new ExtendedHandleCaps();
    expect(peerQuery.call({}, 0, 1, peer)).toBe(0);
    expect(handleQuery.call(null, 1n, 0, 1, handle)).toBe(0);
    expect(handleQuery.call(null, 1n, 0, 1, extended)).toBe(0);
    expect(peer.scissor & 0x1000000).toBe(0x1000000);
    expect(extended.scissor).toBe(peer.scissor);
    expect(extended.pixelVersion).toBe(0xffff0200 | 0);
    expect(handle.pixelVersion).toBe(extended.pixelVersion);
    expect(handle).not.toHaveProperty('scissor');
});

test('D3D shader constants retain their values across linked layouts and indirect addressing', () => {
    const vertex = shader(0xfffe0200, 0x02000001, 0xc00f0000, 0xa0e40002); // mov oPos, c2
    const pixel = shader(0xffff0200, 0x02000001, 0x800f0800, 0xa0e4001f); // mov oC0, c31
    const indexed = shader(0xfffe0200, 0x03000001, 0xc00f0000, 0xa0e42002, 0xb0000000); // mov oPos, c[a0.x+2]
    const registers = Float32Array.from({ length: PROGRAM_REGISTER_FLOATS }, (_, i) => i);
    const pair = direct3DProgram(vertex, pixel, registers);
    expect(pair.registers.length).toBe((1 + 3 + 32) * 4);
    pair.pack!({} as never);
    expect(pair.registers.subarray(0, 16)).toEqual(registers.subarray(0, 16));
    expect(pair.registers.subarray(16)).toEqual(registers.subarray(257 * 4));
    registers[288 * 4] = -7;
    pair.pack!({} as never);
    expect(pair.registers[(4 + 31) * 4]).toBe(-7);
    expect(pair.globals).toContain('d3dPixelBase = 4;');
    expect(pair.fragment!.body).toContain('u.regs[d3dPixelBase + 31]');
    expect(direct3DProgram(indexed, pixel, registers).registers.length).toBe(PROGRAM_REGISTER_FLOATS);
    expect(direct3DProgram(vertex, null, registers).registers.length).toBe(16);
});

test('D3D sprite shaders use the game pixel grid with an ordinary texture and an affine position', () => {
    const position = [0x0200001f, 0x80000000, 0x900f0000]; // dcl_position v0
    const batch = shader(0xfffe0200, ...position, 0x02000001, 0xc00f0000, 0x90e40000); // mov oPos, v0
    const sprite = shader(0xfffe0200, ...position, 0x03000009, 0xc0080000, 0x90e40000, 0xa0e40003); // dp4 oPos.w, v0, c3
    const pixel = shader(0xffff0200, 0x0200001f, 0x90000000, 0xa00f0800, // dcl_2d s0
        0x03000042, 0x800f0000, 0xb0e40000, 0xa0e40800, 0x02000001, 0x800f0800, 0x80e40000); // texld r0, t0, s0; mov oC0, r0
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    gl.glEnableClientState(GL.GL_VERTEX_ARRAY);
    gl.state.vertexArray.size = 3;
    const registers = new Float32Array(PROGRAM_REGISTER_FLOATS);
    const row = (DIRECT3D_VERTEX_CONSTANT_BASE + 3) * 4;
    const batched = direct3DProgram(batch, pixel, registers);
    const transformed = direct3DProgram(sprite, pixel, registers);
    expect(batched.screenSprite?.(gl.state)).toBe(false);
    gl.glBindTexture(GL.GL_TEXTURE_2D, 1);
    registers.set([0, 0, 0, 1], row);
    expect(batched.screenSprite?.(gl.state)).toBe(true);
    expect(transformed.screenSprite?.(gl.state)).toBe(true);
    registers[row + 2] = 1; // A perspective draw reuses the same linked program.
    expect(transformed.screenSprite?.(gl.state)).toBe(false);
    gl.boundTexture(GL.GL_TEXTURE_2D).renderAttachment = true;
    expect(batched.screenSprite?.(gl.state)).toBe(false);
});

test('counted Unsafe float stores preserve unaligned bits, forward overlap and a failing prefix', () => {
    const unsafe = Unsafe.theUnsafe;
    const base = memory.allocate(64);
    const values = Float32Array.of(-0, Infinity, NaN, -1.5);
    try {
        // Include a signaling NaN. Compare to the scalar JVM implementation, including its conversion to float.
        new Uint32Array(values.buffer)[2] = 0x7f800001;
        values.forEach((value, i) => unsafe.putFloat(base + BigInt(1 + i * 4), value));
        unsafe.putFloatArray(base + 17n, values);
        expect(memory.view(base + 17n, 16)).toEqual(memory.view(base + 1n, 16));
        const alias = new Float32Array(memory.nativeMemory().buffer, Number(base) + 36, 3);
        alias.set([1, 2, 3]);
        unsafe.putFloatArray(base + 40n, alias);
        expect([...alias]).toEqual([1, 1, 1]);
        expect(() => unsafe.putFloatArray(base + 60n, Float32Array.of(45, 67))).toThrow(RangeError);
        expect(new DataView(memory.nativeMemory().buffer).getFloat32(Number(base) + 60, true)).toBe(45);
        unsafe.putFloatArray(0n, new Float32Array());
    } finally {
        memory.free(base);
    }
});

test('Unsafe graphic-buffer writes preserve unaligned values, allocation bounds and memory growth', () => {
    const unsafe = Unsafe.theUnsafe;
    const base = memory.allocate(16);
    try {
        unsafe.putByte(base, 0x80);
        unsafe.putShort(base + 1n, 0x1234);
        unsafe.putInt(base + 3n, 0x12345678);
        expect(unsafe.getInt(base + 3n)).toBe(0x12345678);
        unsafe.putFloat(base + 7n, -1.5);
        expect(Array.from(memory.view(base, 11))).toEqual([128, 52, 18, 120, 86, 52, 18, 0, 0, 192, 191]);
        expect(() => unsafe.putInt(base + 13n, 1)).toThrow(RangeError);
        memory.nativeMemory().grow(1);
        unsafe.putInt(base + 12n, 0x01020304);
        expect(unsafe.getInt(Number(base) + 12)).toBe(0x01020304);
        expect(() => unsafe.getInt(base + 13n)).toThrow(RangeError);
        expect(Array.from(memory.view(base + 12n, 4))).toEqual([4, 3, 2, 1]);
    } finally {
        memory.free(base);
    }
    expect(() => unsafe.putByte(base, 1)).toThrow(RangeError);
    const smaller = memory.allocate(2);
    try {
        expect(smaller).toBe(base);
        unsafe.putShort(smaller, -1);
        expect(() => unsafe.putInt(smaller, 1)).toThrow(RangeError);
        expect(Array.from(memory.view(smaller, 2))).toEqual([255, 255]);
    } finally {
        memory.free(smaller);
    }
});

test('742 bloom submits a triangle whose only vertex stream is TEXCOORD0', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, {
        gpu: Object.create(GpuDevice.prototype),
        alphaBits: 0,
        targets() { throw new Error('unexpected framebuffer access'); },
        front() { throw new Error('unexpected front buffer access'); }
    });
    const coords = ByteBuffer.wrap(new Uint8Array(Float32Array.of(0, 1, 2).buffer));
    gl.glTexCoordPointer(1, GL.GL_FLOAT, 0, coords);
    gl.glEnableClientState(GL.GL_TEXTURE_COORD_ARRAY);
    // vs_2_0, dcl_texcoord0 v0, mov oPos, v0, end
    const words = Uint32Array.of(0xfffe0200, 0x0200001f, 0x80000005, 0x900f0000, 0x02000001, 0xc00f0000, 0x90e40000, 0xffff);
    const shader = translateDirect3DShader(new Uint8Array(words.buffer));
    const program = direct3DProgram(shader, null, new Float32Array(PROGRAM_REGISTER_FLOATS));
    const draw = spyOn(IndexedRenderer.prototype, 'draw').mockImplementation(() => {});
    const indexed = spyOn(IndexedRenderer.prototype, 'drawOffset').mockImplementation(() => {});
    try {
        gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3);
        expect(draw).not.toHaveBeenCalled();
        gl.setDirect3DProgram(program);
        gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3);
        expect(draw).toHaveBeenCalledTimes(1);
        expect(draw.mock.calls[0].slice(2)).toEqual([3, 0, 2, 'triangle-list']);
        gl.glDrawElements(GL.GL_TRIANGLES, 3, GL.GL_UNSIGNED_SHORT, 0n);
        gl.drawDirect3DIndices(4, 0, 0, 1);
        expect(indexed).toHaveBeenCalledTimes(2);
        gl.setDirect3DProgram(null);
        gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3);
        expect(draw).toHaveBeenCalledTimes(1);
    } finally {
        draw.mockRestore();
        indexed.mockRestore();
    }
});

test('jaclib copies native geometry between addresses, including overlapping buffer slices', async () => {
    await JaclibLibrary.load();
    jniLoadFile('jaclib.dll');
    const copy = new JniMethod('jaclib/memory/heap/NativeHeap', 'copy', '(JJI)V');
    const heap = {};
    const source = memory.allocate(4);
    const destination = memory.allocate(6);
    try {
        memory.view(source, 4).set([10, 20, 30, 40]);
        memory.view(destination, 6).fill(0xab);
        copy.call(heap, destination + 1n, source, 4);
        expect([...memory.view(destination, 6)]).toEqual([0xab, 10, 20, 30, 40, 0xab]);
        copy.call(heap, destination + 2n, destination + 1n, 3);
        expect([...memory.view(destination, 6)]).toEqual([0xab, 10, 10, 20, 30, 0xab]);
        copy.call(heap, 0n, 0n, 0);
    } finally {
        memory.free(destination);
        memory.free(source);
    }
});

test('JNI direct addresses follow existing slices and typed views through pinning and native memory growth', async () => {
    await JaclibLibrary.load();
    jniLoadFile('jaclib.dll');
    const address = new JniMethod('jaclib/memory/DirectBufferHelper', 'getDirectBufferAddress', '(Ljava/lang/Object;)J');
    const buffer = ByteBuffer.allocateDirect(16);
    buffer.putInt(4, 0x12345678).position(4);
    const slice = buffer.slice(), words = slice.asIntBuffer();
    const base = address.call(null, buffer) as bigint;
    expect(base).toBeGreaterThan(0n);
    expect(address.call(null, slice)).toBe(base + 4n);
    expect(address.call(null, words)).toBe(base + 4n);
    expect(address.call(null, ByteBuffer.allocate(8))).toBe(0n);
    expect(Array.from(memory.view(base + 4n, 4))).toEqual([0x12, 0x34, 0x56, 0x78]);
    const reserve = memory.allocate(memory.nativeMemory().buffer.byteLength);
    try {
        memory.view(base + 4n, 4)[0] = 0x21;
        expect(words.get(0)).toBe(0x21345678);
        slice.putInt(0, 0x456789ab);
        expect(buffer.getInt(4)).toBe(0x456789ab);
        expect(address.call(null, slice)).toBe(base + 4n);
    } finally {
        memory.free(reserve);
    }
});

test('742 jagdx links the static COM ABI and reads a native D3DVERTEXELEMENT9 array', async () => {
    await JagdxLibrary.load();
    jniLoadFile('jagdx.dll');
    const create = new JniMethod('jagdx/IDirect3DDevice', 'CreateVertexDeclaration', '(JJ)J');
    const add = new JniMethod('jagdx/IUnknown', 'AddRef', '(J)I');
    const release = new JniMethod('jagdx/IUnknown', 'Release', '(J)I');
    const block = memory.allocate(16);
    try {
        memory.view(block, 16).set([0, 0, 12, 0, 2, 0, 3, 1, 255, 0, 0, 0, 17, 0, 0, 0]);
        const handle = create.call(null, 0n, block) as bigint;
        expect(peerObject<DeclarationResource>(handle)?.elements).toEqual([{ stream: 0, offset: 12, type: 2, method: 0, usage: 3, usageIndex: 1 }]);
        expect(add.call(null, handle)).toBe(2);
        expect(release.call(null, handle)).toBe(1);
        expect(release.call(null, handle)).toBe(0);
        expect(peerObject(handle)).toBeNull();
        memory.view(block, 16)[8] = 16;
        expect(create.call(null, 0n, block)).toBe(0n);
    } finally {
        memory.free(block);
    }
    const legacy = new JniMethod('jagdx/IDirect3DDevice', 'BeginScene', '()I');
    const modern = new JniMethod('jagdx/IDirect3DDevice', 'BeginScene', '(J)I');
    expect(legacy.call(null)).toBe(0);
    expect(modern.call(null, 1n)).toBe(0);
});

test('742 jagdx handle-first natives reach their object with every argument, and a destroyed handle stops resolving', async () => {
    await JagdxLibrary.load();
    jniLoadFile('jagdx.dll');
    const native = (name: string, descriptor: string) => new JniMethod('jagdx/D3DLIGHT', name, descriptor);
    const handle = native('Create', '()J').call(null) as bigint;
    native('SetDiffuse', '(JFFFF)V').call(null, handle, 0.25, 0.5, 0.75, 1);
    native('SetSpotParams', '(JFFF)V').call(null, handle, 1, 2, 3);
    native('SetType', '(JI)V').call(null, handle, 3);
    const light = peerObject<LightStruct>(handle)!;
    expect(Array.from(light.diffuse)).toEqual([0.25, 0.5, 0.75, 1]);
    expect([light.falloff, light.theta, light.phi, light.type]).toEqual([1, 2, 3, 3]);
    native('Destroy', '(J)V').call(null, handle);
    expect(peerObject(handle)).toBeNull();
    expect(() => native('SetRange', '(JF)V').call(null, handle, 5)).toThrow('D3DLIGHT released');
});

test('shader samplers only conflict when active targets share a texture unit', () => {
    const vertex = new GlslShader(1n, GL.GL_VERTEX_SHADER_ARB);
    const fragment = new GlslShader(2n, GL.GL_FRAGMENT_SHADER_ARB);
    vertex.source = 'void main(){gl_Position=gl_Vertex;}';
    fragment.source = '#define ShaderMode 4\n' +
        'uniform sampler2D ui; uniform samplerCube sky; uniform sampler3D unused;' +
        'void main(){gl_FragColor=texture2D(ui,vec2(0.0))+textureCube(sky,vec3(1.0));' +
        'if(ShaderMode==2||ShaderMode==3){gl_FragColor+=texture3D(unused,vec3(0.0));}}';
    vertex.compile();
    fragment.compile();
    const program = new GlslProgram(3n);
    program.shaders.add(vertex);
    program.shaders.add(fragment);
    program.link();
    expect(program.linked).toBe(true);
    expect(program.uniformLocation('unused')).toBe(-1);
    expect(program.indexedProgram()).toBeNull();
    program.setUniform(program.uniformLocation('sky'), 1);
    expect([...program.indexedProgram()!.fragment!.samplers]).toEqual([[0, SamplerDimension.TwoD], [1, SamplerDimension.Cube]]);
});

test('742 light uniforms only read the remaining elements of a GLSL array', () => {
    const vertex = new GlslShader(1n, GL.GL_VERTEX_SHADER_ARB);
    vertex.source = 'uniform vec4 lights[4]; void main(){gl_Position=gl_Vertex+lights[3];}';
    vertex.compile();
    const program = new GlslProgram(2n);
    program.shaders.add(vertex);
    program.link();
    expect(program.linked).toBe(true);
    const location = program.uniformLocation('lights[2]');
    const values = Float32Array.of(0, 1, 2, 3, 4, 5, 6, 7, 8);
    expect(program.setUniformVectors(location, 4, 8, values, 1)).toBe(true);
    expect(Array.from(program.indexedProgram()!.registers.subarray(8, 16))).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
    expect(program.setUniformVectors(location, 4, 8, values, 2)).toBe(false);
});

test('742 half-float render textures retain signed HDR values across an upload and a subimage', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    const target = GL.GL_TEXTURE_2D;
    gl.glTexImage2D(target, 0, GL.GL_RGBA16F, 2, 1, 0, GL.GL_RGBA, GL.GL_HALF_FLOAT, null);
    const half = Uint16Array.of(0x4000, 0xbc00, 0, 0x3c00);
    gl.glTexSubImage2D(target, 0, 1, 0, 1, 1, GL.GL_RGBA, GL.GL_HALF_FLOAT, ByteBuffer.wrap(new Uint8Array(half.buffer)));
    gl.glTexSubImage2D(target, 0, 0, 0, 1, 1, GL.GL_RGBA, GL.GL_UNSIGNED_BYTE, ByteBuffer.wrap(Uint8Array.of(255, 0, 0, 255)));
    const bytes = new Uint8Array(16);
    gl.glGetTexImage(target, 0, GL.GL_RGBA, GL.GL_HALF_FLOAT, bytes);
    expect(Array.from(new Uint16Array(bytes.buffer))).toEqual([0x3c00, 0, 0, 0x3c00, ...half]);
});

test('jagdx uploads and downloads emissive A32B32G32R32F material rows at the caller pitch', () => {
    const surface = { width: 2, height: 2 };
    for (const nativeFloat of [true, false]) {
        const device = { lost: new Promise(() => {}), features: new Set(nativeFloat ? ['float32-filterable', 'float32-blendable'] : []) };
        const gpu = new GpuDevice(device as unknown as GPUDevice, 'bgra8unorm');
        const drawable = new WebGpuDrawableFactory(FALLBACK_CAPS_PROFILE, { device: gpu }).getGLDrawable(surface, null, null) as WebGpuDrawable;
        const context = drawable.createContext(null) as WebGpuContext;
        const gl = context.driver();
        gl.attach({ gpu, alphaBits: 8, targets: () => drawable.targets(gpu), front() { throw new Error('unexpected present'); } });
        const d3d = new Direct3DDevice(drawable, context, gl);
        const address = memory.allocate(48);
        try {
            const texture = d3d.createTexture(SamplerDimension.TwoD, 1, 2, 1, 1, 0, 116);
            expect(texture).not.toBeNull();
            const bytes = memory.view(address, 48);
            const floats = new Float32Array(bytes.buffer, bytes.byteOffset, 12);
            floats.set([4.0001, -2, 0.5, 1], 0);
            floats.set([3, -1, 0.25, 1], 6);
            expect(d3d.transferTexture(texture!, true, 0, 0, 0, 0, 0, 1, 2, 1, 24, address)).toBe(0);
            bytes.fill(0xa5);
            expect(d3d.transferTexture(texture!, false, 0, 0, 0, 0, 0, 1, 2, 1, 24, address)).toBe(0);
            expect(Array.from(floats.subarray(0, 4))).toEqual([nativeFloat ? Math.fround(4.0001) : 4, -2, 0.5, 1]);
            expect(Array.from(floats.subarray(6, 10))).toEqual([3, -1, 0.25, 1]);
            expect(bytes.subarray(16, 24).every(b => b === 0xa5)).toBe(true);
            expect(gl.texLevelParameter(GL.GL_TEXTURE_2D, 0, GL.GL_TEXTURE_INTERNAL_FORMAT)).toBe(GL.GL_RGBA32F_ARB);
        } finally {
            memory.free(address);
            d3d.dispose();
        }
    }
});

test('permanent local GPU loss reports a counted Present failure before an additional swap chain can blit', async () => {
    const gpu = new GpuDevice({ lost: Promise.resolve({ message: 'GPU process exited' }) } as GPUDevice, 'bgra8unorm');
    const drawable = new WebGpuDrawableFactory(FALLBACK_CAPS_PROFILE, { device: gpu }).getGLDrawable({ width: 8, height: 8 }, null, null) as WebGpuDrawable;
    const context = drawable.createContext(null) as WebGpuContext;
    const device = new Direct3DDevice(drawable, context, context.driver());
    const handle = createPeer(device);
    const chain = jagdxNative('jagdx/IDirect3DDevice', 'GetSwapChain', '(JI)J')(null, handle, 0) as bigint;
    const additional = new SwapChainResource(device, device.windowSurface(false));
    const blit = spyOn(device, 'stretchRect');
    try {
        await Promise.resolve();
        expect(jagdxNative('jagdx/IDirect3DSwapChain', 'Present', '(JI)I')(null, chain, 0)).toBe(E_FAIL);
        expect(additional.present()).toBe(E_FAIL);
        expect(blit).not.toHaveBeenCalled();
        expect(jagdxNative('jagdx/IDirect3DDevice', 'TestCooperativeLevel', '(J)I')(null, handle)).toBe(D3DERR_DEVICELOST);
        expect(jagdxNative('jagdx/IDirect3DDevice', 'TestCooperativeLevel', '()I')(handle)).toBe(D3DERR_DEVICENOTRESET);
        expect(jagdxNative('jagdx/IDirect3DDevice', 'Reset', '(Ljagdx/D3DPRESENT_PARAMETERS;)I')(handle, null)).toBe(D3DERR_DEVICELOST);
    } finally {
        blit.mockRestore();
        additional.dispose();
        release(chain);
        release(handle);
    }
});

test('destroying a drawable releases framebuffer storage still owned by its context exactly once', () => {
    const drawable = new WebGpuDrawableFactory(FALLBACK_CAPS_PROFILE).getGLDrawable({ width: 8, height: 8 }, null, null);
    const context = drawable.createContext(null) as WebGpuContext;
    const gl = context.driver();
    const frames = new Int32Array(2), buffers = new Int32Array(2);
    const destroyFrame = spyOn(FramebufferObject.prototype, 'destroy');
    const destroyBuffer = spyOn(RenderbufferObject.prototype, 'destroy');
    try {
        gl.glGenFramebuffersEXT(2, frames, 0);
        gl.glGenRenderbuffersEXT(2, buffers, 0);
        gl.glDeleteFramebuffersEXT(1, frames, 0);
        gl.glDeleteRenderbuffersEXT(1, buffers, 0);
        expect(destroyFrame).toHaveBeenCalledTimes(1);
        expect(destroyBuffer).toHaveBeenCalledTimes(1);
        context.destroy();
        context.destroy();
        expect(destroyFrame).toHaveBeenCalledTimes(2);
        expect(destroyBuffer).toHaveBeenCalledTimes(2);
    } finally {
        destroyFrame.mockRestore();
        destroyBuffer.mockRestore();
    }
});

test('in-place post-processing copies the latest colour after each pass and retires replaced scratch storage', () => {
    const events: string[] = [];
    const retired: GPUTexture[] = [];
    const copies: GPUTexture[] = [];
    const images: GPUTextureDescriptor[] = [];
    let attachment: GPUTexture;
    const encoder = {
        beginRenderPass() {
            events.push('begin');
            return { draw() {}, end() { events.push('end'); } };
        },
        copyTextureToTexture(from: GPUTexelCopyTextureInfo, to: GPUTexelCopyTextureInfo, extent: GPUExtent3DDict) {
            expect(from.texture).toBe(attachment);
            expect(to.texture).not.toBe(attachment);
            expect(from.mipLevel).toBe(to.mipLevel);
            events.push(`copy ${from.mipLevel} ${extent.width}x${extent.height}x${extent.depthOrArrayLayers}`);
            copies.push(to.texture);
        },
        finish() {},
    };
    const gpu = new GpuDevice({
        lost: new Promise(() => {}),
        createCommandEncoder: () => encoder,
        createTexture(descriptor: GPUTextureDescriptor) {
            images.push(descriptor);
            const texture = { destroy() { retired.push(texture as GPUTexture); } };
            return texture;
        },
        queue: { submit() {} },
    } as unknown as GPUDevice, 'bgra8unorm');
    const targets = new SurfaceTargets(gpu, 1, 8, 'rgba16float');
    const attach = () => {
        attachment = {
            width: 8, height: 4, depthOrArrayLayers: 6, dimension: '2d',
            mipLevelCount: 2, format: 'rgba16float', sampleCount: 1,
        } as GPUTexture;
        targets.adoptAttachments(attachment, {} as GPUTextureView, null, null, 8, 4);
        return attachment;
    };

    const addUsage = typeof GPUTextureUsage === 'undefined';
    if (addUsage) Object.defineProperty(globalThis, 'GPUTextureUsage', { configurable: true, value: { COPY_DST: 2, TEXTURE_BINDING: 4 } });
    try {
        const scene = attach();
        expect(targets.colorForSampling(true)).toBe(scene);
        expect(images).toHaveLength(0);
        targets.currentPass().draw(3);
        const first = targets.colorForSampling(false);
        targets.currentPass().draw(3);
        expect(targets.colorForSampling(false)).toBe(first);
        expect(events).toEqual(['begin', 'end', 'copy 0 8x4x6', 'copy 1 4x2x6', 'begin', 'end', 'copy 0 8x4x6', 'copy 1 4x2x6']);
        expect(copies.every(copy => copy === first)).toBe(true);
        expect(images).toHaveLength(1);
        expect(images[0]).toMatchObject({ size: [8, 4, 6], mipLevelCount: 2, format: 'rgba16float' });

        attach();
        const second = targets.colorForSampling(false);
        expect(second).not.toBe(first);
        targets.dispose();
        expect(retired).toHaveLength(0);
        gpu.submit();
        expect(retired).toEqual([first, second]);
    } finally {
        if (addUsage) Reflect.deleteProperty(globalThis, 'GPUTextureUsage');
    }
});

test('DirectX preserves the display pixel grid only for a full same-size MSAA texture resolve', () => {
    const pass = { setPipeline() {}, setBindGroup() {}, setViewport() {}, setScissorRect() {}, draw() {}, end() {} };
    const gpu = {
        endPass() {}, getEncoder: () => ({ beginRenderPass: () => pass, copyTextureToTexture() {} }), uniform: () => ({ buffer: {}, offset: 0 }),
        device: { createShaderModule() {}, createBindGroup() {}, createRenderPipeline: () => ({ getBindGroupLayout() {} }) }
    } as unknown as GpuDevice;
    const window = new SurfaceTargets(gpu, 4, 0);
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, { gpu, alphaBits: 0, targets: () => window, front() { throw new Error(); } });
    gl.glBindFramebufferEXT(GL.GL_READ_FRAMEBUFFER_EXT, gl.createDirect3DFramebuffer());
    gl.glBindFramebufferEXT(GL.GL_DRAW_FRAMEBUFFER_EXT, gl.createDirect3DFramebuffer());
    gl.glBindTexture(GL.GL_TEXTURE_2D, 1);
    gl.glTexParameteri(GL.GL_TEXTURE_2D, GL.GL_TEXTURE_MIN_FILTER, GL.GL_LINEAR);
    gl.glTexImage2D(GL.GL_TEXTURE_2D, 0, GL.GL_RGBA, 8, 6, 0, GL.GL_RGBA, GL.GL_UNSIGNED_BYTE, null);
    gl.glFramebufferTexture2DEXT(GL.GL_DRAW_FRAMEBUFFER_EXT, GL.GL_COLOR_ATTACHMENT0_EXT, GL.GL_TEXTURE_2D, 1, 0);
    const texture = gl.samplerTexture(0, SamplerDimension.TwoD)!;
    const version = texture.version;
    const image = (width: number, height: number, sampleCount: number) => ({
        width: 8, height: 6, layer: 0, level: 0,
        texture: { width, height, sampleCount, format: 'rgba8unorm', createView() {} } as unknown as GPUTexture
    });
    const read = spyOn(FramebufferObject.prototype, 'readSource').mockReturnValue(image(16, 12, 4));
    const draw = spyOn(FramebufferObject.prototype, 'drawDestination').mockReturnValue(image(8, 6, 1));
    const scale = spyOn(texture, 'setRenderScale');
    try {
        expect(gl.stretchDirect3DSurfaces(1, 0, 7, 6, 1, 0, 7, 6, false)).toBe(true);
        expect(gl.stretchDirect3DSurfaces(0, 0, 8, 6, 0, 0, 4, 3, false)).toBe(true);
        const resolve = () => gl.stretchDirect3DSurfaces(0, 0, 8, 6, 0, 0, 8, 6, false);
        read.mockReturnValue(image(8, 6, 1));
        expect(resolve()).toBe(true);
        expect(scale).not.toHaveBeenCalled();
        read.mockReturnValue(image(16, 12, 4));
        expect(resolve()).toBe(true);
        expect(scale).toHaveBeenLastCalledWith(2, 2);
        expect(resolve()).toBe(true);
        expect(texture.version).toBe(version + 1);
        read.mockReturnValue(image(8, 6, 4));
        expect(resolve()).toBe(true);
        expect(scale).toHaveBeenLastCalledWith(1, 1);
        expect(resolve()).toBe(true);
        expect(texture.version).toBe(version + 2);
    } finally {
        scale.mockRestore();
        draw.mockRestore();
        read.mockRestore();
    }
});

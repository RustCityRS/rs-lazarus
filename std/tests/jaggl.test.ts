import { expect, mock, spyOn, test } from 'bun:test';
import { GLX as GL } from '../src/gpu/GlEnums';
import { FALLBACK_CAPS_PROFILE } from '../src/gpu/CapsProfile';
import { unpackImage } from '../src/gpu/TextureObject';
import WebGpuGL from '../src/gpu/WebGpuGL';
import { GlslProgram, GlslShader } from '../src/gpu/ShaderObjects';
import { indexedShader } from '../src/gpu/shaders/indexedShader';
import { decodeS3tc } from '../src/gpu/S3tc';
import { packTextureImage } from '../src/gpu/TextureReadback';
import { OpenGL } from '../src/natives/jaggl/OpenGL';
import * as memory from '../src/natives/memory';
import { System } from '../src/java/lang/System';
import { ByteArrayInputStream } from '../src/java/io/ByteArrayInputStream';
import { ImageIO } from '../src/javax/imageio/ImageIO';
import ByteBuffer from '../src/java/nio/ByteBuffer';
import type { GpuDevice } from '../src/gpu';
import SurfaceTargets from '../src/gpu/SurfaceTargets';
import DrawPass from '../src/gpu/DrawPass';
import { FramebufferObject } from '../src/gpu/FramebufferObject';

test('GL alpha-to-coverage follows the multisample and enable state', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    gl.glDisable(GL.GL_SAMPLE_ALPHA_TO_COVERAGE);
    expect(gl.state.alphaToCoverageEnabled(4)).toBe(false);
    gl.glEnable(GL.GL_SAMPLE_ALPHA_TO_COVERAGE);
    expect(gl.state.alphaToCoverageEnabled(4)).toBe(true);
    expect(gl.state.alphaToCoverageEnabled(1)).toBe(false);
    gl.glPushAttrib(GL.GL_ENABLE_BIT);
    gl.glDisable(GL.GL_MULTISAMPLE);
    expect(gl.state.alphaToCoverageEnabled(4)).toBe(false);
    gl.glDisable(GL.GL_SAMPLE_ALPHA_TO_COVERAGE);
    gl.glPopAttrib();
    expect(gl.state.alphaToCoverageEnabled(4)).toBe(true);
});

test('GL draws forward the model matrix index independently of their vertex and index offsets', () => {
    const draw = mock(() => {});
    const drawIndexed = mock(() => {});
    const pass = new DrawPass({ draw, drawIndexed } as unknown as GPURenderPassEncoder);

    pass.draw(6, 12, 37);
    pass.drawIndexed(9, 18, -3, 81);
    expect(draw).toHaveBeenCalledWith(6, 1, 12, 37);
    expect(drawIndexed).toHaveBeenCalledWith(9, 1, 18, -3, 81);

    pass.draw(3);
    pass.drawIndexed(3, 0);
    expect(draw).toHaveBeenLastCalledWith(3, 1, 0, 0);
    expect(drawIndexed).toHaveBeenLastCalledWith(3, 1, 0, 0, 0);
});

test('each indexed draw resolves its target once and restores framebuffer winding on error', () => {
    let bottomUp = false;
    const targets = mock(() => ({ bottomUp } as SurfaceTargets));
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, {
        gpu: {} as GpuDevice, alphaBits: 0, targets,
        front() { throw new Error('unexpected front buffer'); }
    });
    gl.glEnableClientState(GL.GL_VERTEX_ARRAY);
    const winding: number[] = [];
    gl.translatedProgram = () => {
        winding.push(gl.state.frontFace);
        if (bottomUp) throw new Error('draw failed');
        return undefined;
    };
    gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3);
    bottomUp = true;
    expect(() => gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3)).toThrow('draw failed');
    expect(gl.state.frontFace).toBe(GL.GL_CCW);
    expect(winding).toEqual([GL.GL_CCW, GL.GL_CW]);
    expect(targets).toHaveBeenCalledTimes(2);
});

test('a failed client vertex upload retries the changed bytes in the same submission', () => {
    const vertices = new Float32Array([0, 0, 1, 0, 0, 1]);
    const uploaded: number[] = [];
    let fail = false;
    const create = () => ({});
    const gpu = {
        epoch: 1, uniformOffsetAlignment: 256,
        device: {
            createBuffer: create, createShaderModule: create, createRenderPipeline: create,
            createBindGroupLayout: create, createPipelineLayout: create, createBindGroup: create
        },
        stageDrawBytes(_buffer: GPUBuffer, _offset: number, bytes: Uint8Array) {
            if (bytes.buffer !== vertices.buffer) return;
            if (fail) throw new Error('vertex upload failed');
            uploaded.push(new Float32Array(bytes.buffer, bytes.byteOffset, 1)[0]);
        }
    } as unknown as GpuDevice;
    const pass = {
        setPipeline() {}, setBindGroup() {}, setBindGroupOffsets() {}, setVertexBuffer() {}, setViewport() {}, setScissorRect() {}, draw() {}
    };
    const target = {
        width: 32, height: 32, logicalWidth: 32, logicalHeight: 32, scaleX: 1, scaleY: 1,
        format: 'rgba8unorm', hasDepth: true, bottomUp: false, sampleCount: 1, alphaBits: 8, currentPass: () => pass
    } as unknown as SurfaceTargets;
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, {
        gpu, alphaBits: 8, targets: () => target,
        front() { throw new Error('unexpected front buffer'); }
    });
    const constants = {
        GPUBufferUsage: { VERTEX: 1, INDEX: 2, UNIFORM: 4, COPY_DST: 8 },
        GPUShaderStage: { VERTEX: 1, FRAGMENT: 2 },
        GPUColorWrite: { ALL: 15 }
    };
    const missing = Object.entries(constants).filter(([key]) => !(key in globalThis));
    try {
        for (const [key, value] of missing) Object.defineProperty(globalThis, key, { configurable: true, value });
        gl.glViewport(0, 0, 32, 32);
        gl.glEnableClientState(GL.GL_VERTEX_ARRAY);
        gl.glVertexPointer(2, GL.GL_FLOAT, 0, ByteBuffer.wrap(new Uint8Array(vertices.buffer)));
        const draw = () => gl.glDrawArrays(GL.GL_TRIANGLES, 0, 3);
        draw();
        vertices[0] = 0.5;
        fail = true;
        expect(draw).toThrow('vertex upload failed');
        fail = false;
        draw();
        draw(); // Unchanged bytes can reuse the successful retry.
        expect(uploaded).toEqual([0, 0.5]);
    } finally {
        for (const [key] of missing) Reflect.deleteProperty(globalThis, key);
    }
});

test('GL bloom can exchange color-only and depth-attached FBOs without allocating scratch textures', () => {
    const passes: GPURenderPassDescriptor[] = [];
    const gpu = {
        endPass() {},
        releasePass() {},
        claimPass() {
            return { beginRenderPass(desc: GPURenderPassDescriptor) { passes.push(desc); return { end() {} }; } };
        },
    } as unknown as GpuDevice;
    const targets = new SurfaceTargets(gpu, 1, 8);
    const color = {} as GPUTexture;
    const depth = {} as GPUTexture;
    const colorView = {} as GPUTextureView;
    const depthView = {} as GPUTextureView;
    for (const size of [256, 128, 256]) {
        const attachDepth = size === 128;
        targets.adoptAttachments(color, colorView, attachDepth ? depth : null, attachDepth ? depthView : null, size, size);
        targets.beginPass(null, 0.5);
        expect(targets.hasDepth).toBe(attachDepth);
        expect(passes.at(-1)!.depthStencilAttachment?.view).toBe(attachDepth ? depthView : undefined);
        targets.endPass();
    }
});

test('742 GLX bloom resolves the multisampled depth attachment within the GL scissor', () => {
    const view = {} as GPUTextureView;
    const image = (sampleCount: number) => ({
        texture: { width: 16, height: 12, format: 'depth24plus', sampleCount, createView: () => view } as unknown as GPUTexture,
        width: 8, height: 6, level: 0, layer: 0
    });
    const setScissorRect = mock(() => {});
    const beginRenderPass = mock((_desc: GPURenderPassDescriptor) => ({
        setPipeline() {}, setBindGroup() {}, setViewport() {}, setScissorRect, draw() {}, end() {}
    }));
    const gpu = {
        endPass() {}, getEncoder: () => ({ beginRenderPass }), uniform: () => ({ buffer: {}, offset: 0 }),
        device: {
            createShaderModule() {}, createBindGroup() {},
            createRenderPipeline: () => ({ getBindGroupLayout() {} })
        }
    } as unknown as GpuDevice;
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, {
        gpu, alphaBits: 0,
        targets() { throw new Error('unexpected window framebuffer'); },
        front() { throw new Error('unexpected front buffer'); }
    });
    gl.glBindFramebufferEXT(GL.GL_READ_FRAMEBUFFER_EXT, 1);
    gl.glBindFramebufferEXT(GL.GL_DRAW_FRAMEBUFFER_EXT, 2);
    gl.glEnable(GL.GL_SCISSOR_TEST);
    gl.glScissor(1, 2, 4, 3);
    const depth = spyOn(FramebufferObject.prototype, 'depthImage').mockReturnValueOnce(image(4)).mockReturnValueOnce(image(1));
    try {
        const blit = (filter: number) => gl.glBlitFramebufferEXT(0, 0, 8, 6, 0, 0, 8, 6, GL.GL_COLOR_BUFFER_BIT | GL.GL_DEPTH_BUFFER_BIT, filter);
        blit(GL.GL_LINEAR);
        expect(gl.glGetError()).toBe(GL.GL_INVALID_OPERATION);
        expect(beginRenderPass).not.toHaveBeenCalled();
        blit(GL.GL_NEAREST);
        expect(gl.glGetError()).toBe(GL.GL_NO_ERROR);
        expect(beginRenderPass.mock.calls[0][0]).toMatchObject({
            colorAttachments: [], depthStencilAttachment: { view, depthLoadOp: 'load', depthStoreOp: 'store' }
        });
        expect(setScissorRect).toHaveBeenCalledWith(2, 4, 8, 6);
    } finally {
        depth.mockRestore();
    }
});

test('GL unpack can borrow contiguous shadow pixels and still honors offsets, row padding, and bounds', () => {
    const pixels = Uint8Array.from({ length: 12 }, (_, i) => i);
    const unpack = { alignment: 1, rowLength: 0, skipRows: 1, skipPixels: 0 };
    const rows = unpackImage(pixels.subarray(1), 2, 2, 1, 1, unpack, true);
    expect(rows.buffer).toBe(pixels.buffer);
    expect(Array.from(rows)).toEqual([3, 4, 5, 6]);
    const padded = { ...unpack, alignment: 4, skipPixels: 1 };
    expect(Array.from(unpackImage(pixels, 2, 2, 1, 1, padded, true))).toEqual([5, 6, 9, 10]);
    expect(() => unpackImage(pixels.subarray(0, 10), 2, 2, 1, 1, padded, true)).toThrow(RangeError);
});

test('GL subimage display lists keep their source pixels across caller edits and repeated BGRA conversion', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE);
    const target = GL.GL_TEXTURE_2D;
    const pixels = Uint8Array.of(10, 20, 30, 40);
    const list = gl.glGenLists(1);
    gl.glNewList(list, GL.GL_COMPILE);
    gl.glTexSubImage2D(target, 0, 1, 0, 1, 1, GL.GL_BGRA, GL.GL_UNSIGNED_BYTE, ByteBuffer.wrap(pixels));
    gl.glEndList();
    pixels.fill(99);
    for (let replay = 0; replay < 2; replay++) {
        gl.glTexImage2D(target, 0, GL.GL_RGBA, 2, 1, 0, GL.GL_RGBA, GL.GL_UNSIGNED_BYTE, null);
        gl.glCallList(list);
        expect(Array.from(gl.boundTexture(target).baseImage()!.data!)).toEqual([0, 0, 0, 0, 30, 20, 10, 40]);
    }
});

test('742 reads PNG material colors independently of alpha through ImageIO', () => {
    const rgba = 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAABElEQVR4nGP8SnqoswAAAA1JREFUsTGKQSh0JSMAEV8DFg76RT4AAAAASUVORK5CYII=';
    const indexed = 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABAQMAAADO7O3JAAAABlBMVEUlNVmpvs+K9mBsAAAAAnRSTlMAA++anIIAAAAESURBVHicY3CudGe4AAAABklEQVQAAABCAEFCMzFoAAAAAElFTkSuQmCC';
    const grayAlpha = 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAQAAABeK7cBAAAABElEQVR4nGM41nOuGgAAAAlJREFUyZDMDgAD9gE0MDBBRgAAAABJRU5ErkJggg==';
    const read = (png: string) => ImageIO.read(new ByteArrayInputStream(Int8Array.from(atob(png), c => c.charCodeAt(0))));
    expect(Array.from(read(rgba)!.getRGB(0, 0, 2, 1, null, 0, 2))).toEqual([0x00f8b15a, 0x010a0603]);
    expect(Array.from(read(indexed)!.getRGB(0, 0, 2, 1, null, 0, 2))).toEqual([0x00253559, 0x03a9becf]);
    expect(Array.from(read(grayAlpha)!.getRaster().getPixels(0, 0, 2, 1, null))).toEqual([201, 0, 99, 7]);
});

test('742 decodes JPEG through ImageIO without waiting, matching libjpeg', () => {
    // Pillow 12 (libjpeg-turbo, JDCT_ISLOW, fancy upsampling) encoded these 5x2 images and decoded the expected pixels.
    const bytes = (b64: string) => new ByteArrayInputStream(Int8Array.from(atob(b64), c => c.charCodeAt(0)));
    const baseline422 = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAACAAUDASEAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDZuLGz1TRdLn1C1gu5vLP7y4jEjfdU9Tk9SaK6sr97CQb1/wCHPg85xeIp4+rCE2knok2lsf/Z';
    const progressive420 = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAYEBQYFBAYGBQYHBwYIChAKCgkJChQODwwQFxQYGBcUFhYaHSUfGhsjHBYWICwgIyYnKSopGR8tMC0oMCUoKSj/2wBDAQcHBwoIChMKChMoGhYaKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCj/wgARCAACAAUDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAX/xAAVAQEBAAAAAAAAAAAAAAAAAAADBf/aAAwDAQACEAMQAAABoh4//8QAFhABAQEAAAAAAAAAAAAAAAAAAgME/9oACAEBAAEFAnMWz//EABcRAAMBAAAAAAAAAAAAAAAAAAABBDP/2gAIAQMBAT8Bp1Z//8QAFxEAAwEAAAAAAAAAAAAAAAAAAAIEM//aAAgBAgEBPwGbJT//xAAZEAEAAgMAAAAAAAAAAAAAAAACAxEAATH/2gAIAQEABj8ChUoLVdWrz//EABgQAAIDAAAAAAAAAAAAAAAAAAABMUFR/9oACAEBAAE/IaBSBoWn/9oADAMBAAIAAwAAABAH/8QAFhEBAQEAAAAAAAAAAAAAAAAAsQAB/9oACAEDAQE/EAmX/8QAFhEAAwAAAAAAAAAAAAAAAAAAAAGh/9oACAECAQE/EJkf/8QAGRABAAIDAAAAAAAAAAAAAAAAAQAxEUGB/9oACAEBAAE/EMtSTfTYW1ez/9k=';
    const progressiveGray = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAoHBwgHBgoICAgLCgoLDhgQDg0NDh0VFhEYIx8lJCIfIiEmKzcvJik0KSEiMEExNDk7Pj4+JS5ESUM8SDc9Pjv/wgALCAACAAUBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAABf/aAAgBAQAAAAFr/8QAFhABAQEAAAAAAAAAAAAAAAAAAwEC/9oACAEBAAEFAhI7n//EABoQAAAHAAAAAAAAAAAAAAAAAAABAgMRMVH/2gAIAQEABj8Ck203g//EABYQAQEBAAAAAAAAAAAAAAAAAAEAQf/aAAgBAQABPyFai6Tf/9oACAEBAAAAEH//xAAXEAEBAQEAAAAAAAAAAAAAAAABEQAh/9oACAEBAAE/EF4tCgoBOzf/2Q==';

    const colour = ImageIO.read(bytes(baseline422));
    expect(colour).not.toBeInstanceOf(Promise);
    expect(Array.from(colour!.getRGB(0, 0, 5, 2, null, 0, 5), v => v >>> 0)).toEqual([
        0xffc3e59b, 0xffbfdf9e, 0xffb6d4a2, 0xff587966, 0xff00293f, 0xff745e12, 0xff9f9b51, 0xffbad794, 0xff9ae7b3, 0xff47ccb7,
    ]);
    expect(Array.from(ImageIO.read(bytes(progressive420))!.getRGB(0, 0, 5, 2, null, 0, 5), v => v >>> 0)).toEqual([
        0xffcbe278, 0xffc5d686, 0xffcad0b6, 0xff537173, 0xff00373b, 0xff5f760c, 0xff9eaf5f, 0xffc5cbb1, 0xffb8d6d8, 0xff61b9bd,
    ]);
    const gray = ImageIO.read(bytes(progressiveGray))!;
    expect(gray.getType()).toBe(10);
    expect(Array.from(gray.getRaster().getPixels(0, 0, 5, 2, null))).toEqual([110, 117, 60, 69, 91, 163, 185, 174, 217, 233]);
});

test('742 can read the major and update fields from the runtime Java version', () => {
    const version = System.getProperty('java.version')!;
    expect(version.startsWith('1.')).toBe(true);
    expect(Number.parseInt(version.slice(2), 10)).toBe(8);
    expect(Number.parseInt(version.split('_')[1], 10)).toBeGreaterThan(0);
});

test('647 and 742 retain their distinct swapBuffers JNI descriptors', () => {
    expect(typeof OpenGL.natives['swapBuffers()V']).toBe('function');
    expect(typeof OpenGL.natives['swapBuffers(J)V']).toBe('function');
});

test('interleaved jaggl pointers share only the live native allocation', () => {
    const address = memory.allocate(32);
    const block = memory.blockContaining(address);
    expect(memory.blockContaining(address + 12n)).toBe(block);
    expect(block.byteLength).toBe(32);
    memory.free(address);
    expect(() => memory.blockContaining(address)).toThrow(RangeError);
    const reused = memory.allocate(16);
    try {
        expect(reused).toBe(address);
        expect(memory.blockContaining(reused)).not.toBe(block);
        expect(memory.blockContaining(reused).byteLength).toBe(16);
    } finally {
        memory.free(reused);
    }
});

test('ARB water programs read an unindexed texgen plane from unit zero even when another unit is active', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    const source = `!!ARBvp1.0
        OPTION ARB_position_invariant;
        PARAM waterPlane = state.texgen.eye.s;
        PARAM otherPlane = state.texgen[1].object.t;
        DP4 result.texcoord[0].x, waterPlane, vertex.position;
        DP4 result.texcoord[1].y, otherPlane, vertex.position;
        END`;
    gl.glBindProgramARB(GL.GL_VERTEX_PROGRAM_ARB, 1);
    gl.glProgramStringARB(GL.GL_VERTEX_PROGRAM_ARB, GL.GL_PROGRAM_FORMAT_ASCII_ARB, source.length, source);
    const position = new Int32Array(1);
    gl.glGetIntegerv(GL.GL_PROGRAM_ERROR_POSITION_ARB, position, 0);
    expect(position[0]).toBe(-1);

    gl.glTexGenfv(GL.GL_S, GL.GL_EYE_PLANE, Float32Array.of(0, 1, 0, -60), 0);
    gl.glActiveTexture(GL.GL_TEXTURE1);
    gl.glTexGenfv(GL.GL_T, GL.GL_OBJECT_PLANE, Float32Array.of(0, 0, 1, 7), 0);
    const program = gl.programs.get(1)!;
    program.translated!.pack!(gl.state);
    expect([...program.registers.subarray(program.local.length, program.local.length + 8)]).toEqual([0, 1, 0, -60, 0, 0, 1, 7]);
});

test('ARB state registers refresh live vectors and computed components without overwriting locals', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    const source = `!!ARBvp1.0
        OPTION ARB_position_invariant;
        PARAM material = state.material.diffuse;
        PARAM duplicate = state.material.diffuse;
        PARAM light = state.light[1].diffuse;
        PARAM product = state.lightprod[1].diffuse;
        PARAM halfVector = state.light[1].half;
        PARAM fog = state.fog.params;
        MUL result.color, material, light;
        END`;
    gl.glBindProgramARB(GL.GL_VERTEX_PROGRAM_ARB, 1);
    gl.glProgramStringARB(GL.GL_VERTEX_PROGRAM_ARB, GL.GL_PROGRAM_FORMAT_ASCII_ARB, source.length, source);
    const program = gl.programs.get(1)!;
    const at = program.local.length;
    program.local[at - 1] = 37;
    program.registers[at + 20] = 19;
    program.translated!.pack!(gl.state);
    gl.state.materialFront.diffuse.set([1, 0.5, 0.25, 0.75]);
    gl.state.lights[1].diffuse.set([0.5, 0.5, 0.5, 0]);
    gl.state.lights[1].position.set([0, 0, -2, 1]);
    gl.state.fog.start = 3;
    gl.state.fog.end = 7;
    program.translated!.pack!(gl.state);
    expect([...program.registers.subarray(at - 1, at + 21)]).toEqual([
        37, 1, 0.5, 0.25, 0.75, 0.5, 0.5, 0.5, 0,
        0.5, 0.25, 0.125, 0.75, 0, 0, 0, 1, 1, 3, 7, 0.25, 19,
    ]);
});

test('ARB matrix registers select rows and columns and refresh inverses after a singular transform', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    const source = `!!ARBvp1.0
        OPTION ARB_position_invariant;
        PARAM row = state.matrix.texture[1].row[0];
        PARAM column = state.matrix.texture[1].transpose.row[3];
        PARAM inverseRow = state.matrix.texture[1].inverse.row[0];
        PARAM inverseColumn = state.matrix.texture[1].invtrans.row[3];
        PARAM projection = state.matrix.projection.inverse.row[0];
        MOV result.color, row;
        END`;
    gl.glBindProgramARB(GL.GL_VERTEX_PROGRAM_ARB, 1);
    gl.glProgramStringARB(GL.GL_VERTEX_PROGRAM_ARB, GL.GL_PROGRAM_FORMAT_ASCII_ARB, source.length, source);
    const program = gl.programs.get(1)!;
    const registers = program.registers.subarray(program.local.length, program.local.length + 20);
    const matrix = gl.state.textureMatrix(1);
    matrix[0] = 2;
    matrix[12] = 6;
    gl.state.projection[0] = 4;
    program.translated!.pack!(gl.state);
    expect([...registers]).toEqual([2, 0, 0, 6, 6, 0, 0, 1, 0.5, 0, 0, -3, -3, 0, 0, 1, 0.25, 0, 0, 0]);
    matrix[0] = 0;
    program.translated!.pack!(gl.state);
    expect([...registers.subarray(8, 16)]).toEqual([1, 0, 0, 0, 0, 0, 0, 1]);
    matrix[0] = 4;
    program.translated!.pack!(gl.state);
    expect([...registers.subarray(8, 16)]).toEqual([0.25, 0, 0, -1.5, -1.5, 0, 0, 1]);
});

test('indexed WGSL declares the texture dimension of each linked GLSL sampler', () => {
    const vertex = new GlslShader(1n, GL.GL_VERTEX_SHADER_ARB);
    vertex.source = 'void main() { gl_Position = gl_Vertex; }';
    const fragment = new GlslShader(2n, GL.GL_FRAGMENT_SHADER_ARB);
    fragment.source = `
        uniform sampler2D ground;
        uniform samplerCube sky;
        uniform sampler3D volume;
        void main() {
            gl_FragColor = texture2D(ground, vec2(0.0)) + textureCube(sky, vec3(1.0)) + texture3D(volume, vec3(0.5));
        }
    `;
    vertex.compile();
    fragment.compile();
    const program = new GlslProgram(3n);
    program.shaders.add(vertex);
    program.shaders.add(fragment);
    program.link();
    expect(program.linked).toBe(true);
    program.setUniform(program.uniformLocation('sky'), 1);
    program.setUniform(program.uniformLocation('volume'), 2);

    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    const source = indexedShader(gl.state, [0], [], program.indexedProgram());
    expect(source).toContain('@binding(0) var texture0: texture_2d<f32>;');
    expect(source).toContain('@binding(2) var texture1: texture_cube<f32>;');
    expect(source).toContain('@binding(4) var texture2: texture_3d<f32>;');
});

test('GLSL value functions keep their parameters, locals and definitions scoped to each stage', () => {
    const vertex = new GlslShader(1n, GL.GL_VERTEX_SHADER_ARB);
    vertex.source = 'vec3 remap(vec3 p) { return p; } void main() { gl_Position = vec4(remap(gl_Vertex.xyz), 1.0); }';
    const fragment = new GlslShader(2n, GL.GL_FRAGMENT_SHADER_ARB);
    fragment.source = `
        vec3 remap(in vec3 p) {
            float slice = floor(p.b * 15.0);
            return vec3((slice + p.r) / 16.0, p.g, p.b * 15.0 - slice);
        }
        void main() { gl_FragColor = vec4(remap(gl_Color.rgb), 1.0); }
    `;
    vertex.compile();
    fragment.compile();
    const program = new GlslProgram(3n);
    program.shaders.add(vertex);
    program.shaders.add(fragment);
    program.link();
    expect(program.linked).toBe(true);
    const linked = program.indexedProgram()!;
    expect(linked.globals).toContain('fn glv_remap(');
    expect(linked.globals).toContain('fn glf_remap(');
    expect(linked.globals).toContain('floor(');
    expect(linked.vertex.body).toContain('glv_remap(');
    expect(linked.fragment!.body).toContain('glf_remap(');
});

test('immediate fragment samplers can select a higher unit and reject conflicting sampler targets', () => {
    const gpu = {} as GpuDevice;
    const targets = new SurfaceTargets(gpu, 1, 8);
    targets.width = targets.height = 16;
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true, {
        gpu, alphaBits: 8, targets: () => targets, front() { throw new Error('unexpected front buffer'); }
    });
    const fragment = gl.glCreateShaderObjectARB(GL.GL_FRAGMENT_SHADER_ARB);
    gl.glShaderSourceARB(fragment, `
        uniform sampler2D scene;
        uniform sampler3D lut;
        void main() { gl_FragColor = texture2D(scene, vec2(0.5)) + texture3D(lut, vec3(0.5)); }
    `);
    gl.glCompileShaderARB(fragment);
    const program = gl.glCreateProgramObjectARB();
    gl.glAttachObjectARB(program, fragment);
    gl.glLinkProgramARB(program);
    gl.glUseProgramObjectARB(program);
    gl.glViewport(0, 0, 16, 16);
    const triangle = () => {
        gl.glBegin(GL.GL_TRIANGLES);
        gl.glVertex3f(-1, -1, 0);
        gl.glVertex3f(1, -1, 0);
        gl.glVertex3f(0, 1, 0);
        gl.glEnd();
    };

    gl.glUniform1iARB(gl.glGetUniformLocationARB(program, 'scene'), 2);
    const lut = gl.glGetUniformLocationARB(program, 'lut');
    gl.glUniform1iARB(lut, 3);
    const texture = spyOn(gl, 'glslTexture');
    triangle();
    expect(texture).toHaveBeenCalledWith(2, GL.GL_TEXTURE_2D);
    expect(gl.glGetError()).toBe(GL.GL_NO_ERROR);

    gl.glUniform1iARB(lut, 2);
    triangle();
    expect(gl.glGetError()).toBe(GL.GL_INVALID_OPERATION);
});

test('immediate rectangle coordinates keep the client matrix until the GLSL sampler lookup', () => {
    const gl = new WebGpuGL(FALLBACK_CAPS_PROFILE, true);
    gl.markRectangleTexture(1);
    gl.glBindTexture(GL.GL_TEXTURE_2D, 1);
    gl.glEnable(GL.GL_TEXTURE_2D);
    gl.glMatrixMode(GL.GL_TEXTURE);
    gl.glScalef(2, 2, 1);
    gl.glMatrixMode(GL.GL_MODELVIEW);
    const vertex = () => {
        gl.glBegin(GL.GL_TRIANGLES);
        gl.glTexCoord2f(0.75, 0.75);
        gl.glVertex2f(0, 0);
        gl.glEnd();
    };
    const list = gl.glGenLists(2);
    gl.glNewList(list, GL.GL_COMPILE);
    vertex();
    gl.glEndList();
    gl.glNewList(list + 1, GL.GL_COMPILE);
    gl.glColor4f(1, 1, 1, 1);
    vertex();
    gl.glEndList();

    const fragment = gl.glCreateShaderObjectARB(GL.GL_FRAGMENT_SHADER_ARB);
    gl.glShaderSourceARB(fragment, 'uniform sampler2DRect scene; void main(){ gl_FragColor = texture2DRect(scene, gl_TexCoord[0].xy); }');
    gl.glCompileShaderARB(fragment);
    const program = gl.glCreateProgramObjectARB();
    gl.glAttachObjectARB(program, fragment);
    gl.glLinkProgramARB(program);
    const fixed = spyOn(gl.state, 'fixedTextureMatrix');
    const client = spyOn(gl.state, 'textureMatrix');
    for (const submit of [vertex, () => gl.glCallList(list), () => gl.glCallList(list + 1)]) {
        gl.glUseProgramObjectARB(program);
        fixed.mockClear();
        client.mockClear();
        submit();
        expect(client).toHaveBeenCalledWith(0);
        expect(fixed).not.toHaveBeenCalledWith(0);

        gl.glUseProgramObjectARB(0n);
        submit();
        expect(fixed).toHaveBeenCalledWith(0);
    }
});

test('a fragment program reuses its shader when glUniform changes draw values', () => {
    const shader = new GlslShader(1n, GL.GL_FRAGMENT_SHADER_ARB);
    shader.source = 'uniform sampler2D tex; uniform vec4 tint; void main(){gl_FragColor=tint*texture2D(tex,gl_TexCoord[0].xy);}';
    shader.compile();
    const program = new GlslProgram(2n);
    program.shaders.add(shader);
    program.link();
    expect(program.linked).toBe(true);
    const originalKey = program.key();
    const originalShader = program.fragmentShader('');
    const tint = program.uniformLocation('tint');
    const color = Float32Array.of(1, 0.25, 0.5, 1);
    expect(program.setUniformVectors(tint, 3, 1, color, 0)).toBe(false);
    expect(program.setUniformVectors(tint, 4, 1, color, 0)).toBe(true);
    expect(program.key()).toBe(originalKey);
    expect(program.fragmentShader('')).toEqual(originalShader);
    expect(Array.from(new Float32Array(program.fragmentUniforms!.buffer, tint * 16, 4))).toEqual([1, 0.25, 0.5, 1]);
    program.setUniform(tint, 0);
    program.setUniform(tint, -0);
    expect(new Float32Array(program.fragmentUniforms!.buffer)[tint * 4]).toBe(-0);
    const tex = program.uniformLocation('tex');
    expect(program.setUniformVectors(tex, 1, 1, color, 0)).toBe(false);
    program.setUniform(tex, 1);
    expect(program.key()).not.toBe(originalKey);
    program.setUniform(tex, 0);
    expect(program.key()).toBe(originalKey);
    program.link();
    expect(program.key()).not.toBe(originalKey);
});

test('fragment-only post-processing promotes scalar bounds to the sampled colour width', () => {
    const fragment = new GlslShader(1n, GL.GL_FRAGMENT_SHADER_ARB);
    fragment.source =
        'uniform sampler2DRect scene; void main() {' +
        'vec4 col = texture2DRect(scene, gl_TexCoord[1].xy);' +
        'vec3 rgb = clamp(col.rgb, 0.0, 1.0);' +
        'gl_FragColor = clamp(vec4(rgb, col.a), 0.0, 1.0); }';
    fragment.compile();
    const program = new GlslProgram(2n);
    program.shaders.add(fragment);
    program.link();
    expect(program.linked).toBe(true);
    const { body } = program.fragmentShader('');
    expect(body).toContain('vec3f(0.0), vec3f(1.0)');
    expect(body).toContain('vec4f(0.0), vec4f(1.0)');
    expect(body).toContain('v.uv1, v.uvR.y');
});

test('a linked matrix attribute reserves consecutive indices and a uniform array owns consecutive registers', () => {
    const vertex = new GlslShader(1n, GL.GL_VERTEX_SHADER_ARB);
    vertex.source = 'attribute mat2 basis; attribute vec2 position; uniform vec4 colors[2]; uniform float scale;' +
        'void main(){gl_Position=vec4(basis*position,0.0,scale); gl_FrontColor=colors[1];}';
    vertex.compile();
    const program = new GlslProgram(2n);
    program.shaders.add(vertex);
    program.attributeBindings.set('basis', 0);
    program.link();
    expect(program.log).toBe('');
    expect(program.attributeLocation('basis')).toBe(0);
    expect(program.attributeLocation('position')).toBe(2);
    program.attributeBindings.set('basis', 5);
    expect(program.attributeLocation('basis')).toBe(0);
    const first = program.uniformLocation('colors');
    expect(program.uniformLocation('colors[1]')).toBe(first + 1);
    expect(program.uniformLocation('colors[2]')).toBe(-1);
    const scale = program.uniformLocation('scale');
    program.setUniform(scale, 9);
    expect(program.setUniformVectors(first, 4, 2, Float32Array.of(-1, 1, 2, 3, 4, 5, 6, 7, 8), 1)).toBe(true);
    expect(Array.from(program.indexedProgram()!.registers.slice(0, 9))).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(program.setUniformVectors(first + 1, 4, 2, Float32Array.of(4, 3, 2, 1, 0, 0, 0, 0), 0)).toBe(true);
    expect(program.indexedProgram()!.registers[8]).toBe(9);
});

test('DXT1 preserves transparent texels and GL packs partial rows at the requested offset', () => {
    const format = GL.GL_COMPRESSED_RGBA_S3TC_DXT1_EXT;
    const data = decodeS3tc(format, 3, 2, Uint8Array.of(0, 0, 255, 255, 0b00111001, 0, 0, 0));
    const image = { width: 3, height: 2, depth: 1, border: 0, internalFormat: format, base: GL.GL_RGBA };
    const pack = new Map<number, number>([[GL.GL_PACK_ALIGNMENT, 8], [GL.GL_PACK_SKIP_PIXELS, 1]]);
    const out = new Uint8Array(34).fill(17);
    expect(packTextureImage(image, data, GL.GL_BGRA, GL.GL_UNSIGNED_BYTE, pack, out.subarray(1), false)).toBe(0);
    expect(Array.from(out.slice(4, 17))).toEqual([17, 255, 255, 255, 255, 127, 127, 127, 255, 0, 0, 0, 0]);
    expect(Array.from(out.slice(17, 21))).toEqual([17, 17, 17, 17]);
    expect(out[33]).toBe(17);
});

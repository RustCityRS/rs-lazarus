// jaggl.OpenGL: Jagex's OpenGL binding over the WebGPU GL driver (std/src/gpu).
//
// A jaggl.OpenGL owns surfaces: `init` makes the first on the client's canvas, `prepareSurface`
// adds one per further canvas, `setSurface` switches between them. Each surface is a WebGPU
// drawable with a GL context of its own (`OpenGLContext`, ported from client-ts). The gl* natives
// are static, as in jaggl: they go to the context made current by attachPeer / setSurface.
//
// The calls that take native addresses (glBufferDataARBa, the array pointers and glDrawElements
// with no buffer object bound, glMapBufferARB) read and write the shared native memory
// (`natives/memory`) that jaclib's heaps and hw3d use.

import { createCanvasGlContext, type GraphicsDriver, type WebGpuContext, type WebGpuDrawable } from '../../gpu';
import type Buffer from '../../java/nio/Buffer';
import ByteBuffer from '../../java/nio/ByteBuffer';
import GLContext from '../../javax/media/opengl/GLContext';
import { jniGetField, jniSetField, type ScriptClass, type ScriptNative } from '../../jvm/jni';
import * as memory from '../memory';
import OpenGLContext from './OpenGLContext';

const GL_ARRAY_BUFFER = 0x8892;
const GL_ELEMENT_ARRAY_BUFFER = 0x8893;
const GL_TEXTURE_2D = 0x0de1;
const GL_TEXTURE_RECTANGLE = 0x84f5;
const GL_MAX_RECTANGLE_TEXTURE_SIZE = 0x84f8;
const GL_MAX_TEXTURE_SIZE = 0x0d33;
const GL_EXTENSIONS = 0x1f03;
const GL_TEXTURE0 = 0x84c0;
const GL_TEXTURE_WRAP_S = 0x2802;
const GL_TEXTURE_WRAP_T = 0x2803;
const GL_REPEAT = 0x2901;
const GL_MIRRORED_REPEAT = 0x8370;
const JAGGL_EXTENSIONS = ['GL_ARB_texture_rectangle', 'GL_EXT_framebuffer_object', 'GL_ARB_shader_objects', 'GL_ARB_fragment_shader', 'GL_ARB_texture_float'];

/** One context's GL, plus what the address-taking calls need to know about its buffer objects. */
class Context extends OpenGLContext {
    readonly driver: GraphicsDriver;
    private arrayBuffer = 0;
    private elementBuffer = 0;
    private readonly sizes = new Map<number, number>();
    private readonly mapped = new Map<number, { address: bigint; size: number }>();
    private clientTexture = GL_TEXTURE0;
    // Client arrays pointed at native memory (no buffer object bound), by array: the driver keeps
    // a view of the memory until the draw, and growing the memory replaces its buffer, so a draw
    // after growth points them again.
    private readonly clientArrays = new Map<string, () => void>();
    private clientGeneration = memory.generation();

    constructor(driver: GraphicsDriver) {
        super(driver);
        this.driver = driver;
    }

    private bound(target: number): number {
        return target === GL_ARRAY_BUFFER ? this.arrayBuffer : target === GL_ELEMENT_ARRAY_BUFFER ? this.elementBuffer : 0;
    }

    /** Client memory from `address` to the end of its allocation, as a Buffer GL reads from. */
    private client(address: bigint): Buffer {
        const bytes = memory.tail(address);
        return ByteBuffer.wrap(new Int8Array(bytes.buffer, bytes.byteOffset, bytes.length));
    }

    override glBindBufferARB(target: number, buffer: number): void {
        if (target === GL_ARRAY_BUFFER) this.arrayBuffer = buffer;
        else if (target === GL_ELEMENT_ARRAY_BUFFER) this.elementBuffer = buffer;
        super.glBindBufferARB(target, buffer);
    }

    override glDeleteBuffersARB(n: number, buffers: Int32Array, offset: number): void {
        for (let i = 0; i < n; i++) {
            const id = buffers[offset + i];
            this.sizes.delete(id);
            if (id === this.arrayBuffer) this.arrayBuffer = 0;
            if (id === this.elementBuffer) this.elementBuffer = 0;
        }
        super.glDeleteBuffersARB(n, buffers, offset);
    }

    override glBufferDataARBub(target: number, size: number, bytes: Int8Array | Uint8Array | null, offset: number, usage: number): void {
        this.sizes.set(this.bound(target), size);
        super.glBufferDataARBub(target, size, bytes, offset, usage);
    }

    override glBufferDataARBa(target: number, size: number, address: bigint, usage: number): void {
        this.sizes.set(this.bound(target), size);
        const bytes = address === 0n ? null : memory.view(address, size);
        super.glBufferDataARBub(target, size, bytes, 0, usage);
    }

    // GLXVertexBuffer.unmapWith uploads a buffer's whole capacity from GLXToolkit's scratch buffer, which mapWith
    // hands out when the scratch holds the buffer's used size only, so the read can run past the scratch's
    // allocation. Native code copies whatever memory follows, into bytes no draw reads; here the copy stops at the
    // allocation's end and the rest of the range keeps the buffer's contents.
    override glBufferSubDataARBa(target: number, offset: number, size: number, address: bigint): void {
        const bytes = memory.tail(address);
        super.glBufferSubDataARBub(target, offset, Math.min(size, bytes.length), bytes, 0);
    }

    // ---- GL_ARB_texture_rectangle ------------------------------------------------------------
    //
    // GLToolkit and GLXToolkit keep sprites, fonts and post-processing targets in rectangle textures,
    // which every card of its day had; GLToolkit's power-of-two fallback samples a different region
    // than it uploads. The driver has 2D textures only, so a rectangle texture is a 2D texture of its
    // exact size that the driver knows is a rectangle (markRectangleTexture), and where fixed-function
    // texturing samples one, the driver scales its texel coordinates to 0..1. That is decided as it
    // draws, not here: the clients load texture matrices of their own, some from display lists, and a
    // unit can hold a rectangle texture while it samples a cube map.

    private static target(target: number): number {
        return target === GL_TEXTURE_RECTANGLE ? GL_TEXTURE_2D : target;
    }

    // Rectangle textures (above), and what the driver implements beyond the caps profile JOGL clients share:
    // framebuffer objects, GLSL fragment shaders (ShaderObjects.ts) and float textures, which post-processing and
    // bloom need. GL_ARB_vertex_shader is already in the base list: GLSL vertex shaders are translated too.
    override glGetString(name: number): string | null {
        const value = super.glGetString(name);
        if (name !== GL_EXTENSIONS || value === null) return value;
        const extensions = value.split(' ').filter(e => e !== '');
        for (const extension of JAGGL_EXTENSIONS) if (!extensions.includes(extension)) extensions.push(extension);
        return extensions.join(' ');
    }

    override glGetIntegerv(pname: number, params: Int32Array | null, paramsOffset: number): void {
        super.glGetIntegerv(pname === GL_MAX_RECTANGLE_TEXTURE_SIZE ? GL_MAX_TEXTURE_SIZE : pname, params, paramsOffset);
    }

    override glBindTexture(target: number, texture: number): void {
        if (target === GL_TEXTURE_RECTANGLE) this.driver.markRectangleTexture?.(texture);
        super.glBindTexture(Context.target(target), texture);
    }

    override glEnable(cap: number): void {
        super.glEnable(Context.target(cap));
    }

    override glDisable(cap: number): void {
        super.glDisable(Context.target(cap));
    }

    override glTexImage2Di(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Int32Array | null, offset: number): void {
        super.glTexImage2Di(Context.target(target), level, internalFormat, width, height, border, format, type, pixels, offset);
    }

    override glTexImage2Df(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Float32Array | null, offset: number): void {
        super.glTexImage2Df(Context.target(target), level, internalFormat, width, height, border, format, type, pixels, offset);
    }

    override glTexImage2Dub(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Uint8Array | Int8Array | null, offset: number): void {
        super.glTexImage2Dub(Context.target(target), level, internalFormat, width, height, border, format, type, pixels, offset);
    }

    override glCopyTexImage2D(target: number, level: number, internalFormat: number, x: number, y: number, width: number, height: number, border: number): void {
        super.glCopyTexImage2D(Context.target(target), level, internalFormat, x, y, width, height, border);
    }

    override glTexSubImage2Di(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void {
        super.glTexSubImage2Di(Context.target(target), level, xoffset, yoffset, width, height, format, type, pixels, offset);
    }

    override glTexSubImage2Dub(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Uint8Array | Int8Array, offset: number): void {
        super.glTexSubImage2Dub(Context.target(target), level, xoffset, yoffset, width, height, format, type, pixels, offset);
    }

    override glTexSubImage2Df(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Float32Array, offset: number): void {
        super.glTexSubImage2Df(Context.target(target), level, xoffset, yoffset, width, height, format, type, pixels, offset);
    }

    override glCopyTexSubImage2D(target: number, level: number, xoffset: number, yoffset: number, x: number, y: number, width: number, height: number): void {
        super.glCopyTexSubImage2D(Context.target(target), level, xoffset, yoffset, x, y, width, height);
    }

    // A rectangle texture drawn into through a framebuffer object is GLPostProcessing's capture of part of the window:
    // the driver stores it at the window's display scale, so post-processing keeps rs-lazarus supersampling.
    override glFramebufferTexture2DEXT(target: number, attachment: number, textarget: number, texture: number, level: number): void {
        if (textarget === GL_TEXTURE_RECTANGLE && texture !== 0) this.driver.supersampleRenderTarget?.(texture);
        super.glFramebufferTexture2DEXT(target, attachment, Context.target(textarget), texture, level);
    }

    override glTexParameteri(target: number, pname: number, param: number): void {
        if (target === GL_TEXTURE_RECTANGLE && (pname === GL_TEXTURE_WRAP_S || pname === GL_TEXTURE_WRAP_T) && (param === GL_REPEAT || param === GL_MIRRORED_REPEAT)) return;
        super.glTexParameteri(Context.target(target), pname, param);
    }

    override glTexParameterf(target: number, pname: number, param: number): void {
        super.glTexParameterf(Context.target(target), pname, param);
    }

    /** glMapBufferARB: native memory the size of the bound buffer, uploaded when unmapped. */
    mapBuffer(target: number): bigint {
        const buffer = this.bound(target);
        const size = this.sizes.get(buffer) ?? 0;
        if (buffer === 0 || size <= 0 || this.mapped.has(target)) return 0n;
        const address = memory.allocate(size);
        this.mapped.set(target, { address, size });
        return address;
    }

    unmapBuffer(target: number): boolean {
        const mapping = this.mapped.get(target);
        if (mapping === undefined) return false;
        this.mapped.delete(target);
        super.glBufferSubDataARBub(target, 0, mapping.size, memory.view(mapping.address, mapping.size), 0);
        memory.free(mapping.address);
        return true;
    }

    /** Points client array `key` with `point`, now and again if native memory grows before a draw. */
    private pointClient(key: string, point: () => void): void {
        point();
        this.clientArrays.set(key, point);
    }

    private repointClientArrays(): void {
        if (this.clientGeneration === memory.generation()) return;
        this.clientGeneration = memory.generation();
        for (const [key, point] of this.clientArrays) {
            try {
                point();
            } catch {
                this.clientArrays.delete(key); // its memory is gone: the array is stale anyway
            }
        }
        this.driver.glClientActiveTexture(this.clientTexture);
    }

    override glClientActiveTexture(texture: number): void {
        this.clientTexture = texture;
        super.glClientActiveTexture(texture);
    }

    // Array pointers and indices: an offset into the bound buffer object, or else an address.
    override glVertexPointer(size: number, type: number, stride: number, pointer: bigint): void {
        this.clientArrays.delete('vertex');
        if (this.arrayBuffer !== 0) super.glVertexPointer(size, type, stride, pointer);
        else this.pointClient('vertex', () => this.driver.glVertexPointer(size, type, stride, this.client(pointer)));
    }

    override glNormalPointer(type: number, stride: number, pointer: bigint): void {
        this.clientArrays.delete('normal');
        if (this.arrayBuffer !== 0) super.glNormalPointer(type, stride, pointer);
        else this.pointClient('normal', () => this.driver.glNormalPointer(type, stride, this.client(pointer)));
    }

    override glColorPointer(size: number, type: number, stride: number, pointer: bigint): void {
        this.clientArrays.delete('color');
        if (this.arrayBuffer !== 0) super.glColorPointer(size, type, stride, pointer);
        else this.pointClient('color', () => this.driver.glColorPointer(size, type, stride, this.client(pointer)));
    }

    override glTexCoordPointer(size: number, type: number, stride: number, pointer: bigint): void {
        const unit = this.clientTexture;
        this.clientArrays.delete('texcoord' + unit);
        if (this.arrayBuffer !== 0) super.glTexCoordPointer(size, type, stride, pointer);
        else
            this.pointClient('texcoord' + unit, () => {
                this.driver.glClientActiveTexture(unit);
                this.driver.glTexCoordPointer(size, type, stride, this.client(pointer));
            });
    }

    override glDrawArrays(mode: number, first: number, count: number): void {
        this.repointClientArrays();
        super.glDrawArrays(mode, first, count);
    }

    override glDrawElements(mode: number, count: number, type: number, indices: bigint): void {
        this.repointClientArrays();
        if (this.elementBuffer !== 0) super.glDrawElements(mode, count, type, indices);
        else this.driver.glDrawElements(mode, count, type, this.client(indices));
    }

    // Entry points jaggl has that the client-ts port did not need.
    glColor3ub(red: number, green: number, blue: number): void {
        this.glColor4ub(red, green, blue, -1);
    }

    glTexCoord2i(s: number, t: number): void {
        this.driver.glTexCoord2f(s, t);
    }

    glMultiTexCoord2i(target: number, s: number, t: number): void {
        this.driver.glMultiTexCoord2f(target, s, t);
    }

    glPixelZoom(xfactor: number, yfactor: number): void {
        this.driver.glPixelZoom(xfactor, yfactor);
    }

    glDrawPixelsub(width: number, height: number, format: number, type: number, pixels: Int8Array, offset: number): void {
        this.driver.glDrawPixels(width, height, format, type, ByteBuffer.wrap(pixels, offset, pixels.length - offset));
    }

    glDrawPixelsi(width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void {
        const bytes = new Int8Array(pixels.buffer, pixels.byteOffset + offset * 4, (pixels.length - offset) * 4);
        this.driver.glDrawPixels(width, height, format, type, ByteBuffer.wrap(bytes));
    }

    glMaterialfv(face: number, pname: number, params: Float32Array, offset: number): void {
        const driver = this.driver as unknown as { glMaterialfv?(f: number, p: number, v: Float32Array, o: number): void };
        driver.glMaterialfv?.(face, pname, params, offset);
    }
}

// ---- Surfaces ------------------------------------------------------------------------------

interface Surface {
    readonly drawable: WebGpuDrawable;
    readonly context: WebGpuContext;
    readonly gl: Context;
}

/** The native side of one jaggl.OpenGL (its `peer`). */
interface Instance {
    readonly surfaces: Map<bigint, Surface>;
    surface: bigint;
}

const instances = new Map<bigint, Instance>();
let nextPeer = 1n;
let nextSurface = 1n;
let current: Context | null = null;

function instanceOf(self: object): Instance {
    const instance = instances.get(jniGetField<bigint>(self, 'peer:J'));
    if (instance === undefined) throw new Error('IllegalStateException: jaggl context released');
    return instance;
}

function gl(): Context {
    if (current === null) throw new Error('RuntimeException: no current jaggl context');
    return current;
}

/**
 * A drawable and context on a canvas, supersampled: rendered at display resolution, with the GL
 * window (and so the client's coordinates) at the canvas size.
 */
function createSurface(canvas: object | null, samples: number): Surface | null {
    if (canvas === null) return null;
    const created = createCanvasGlContext(canvas, { samples, supersample: true });
    if (created === null) return null;
    return { drawable: created.drawable, context: created.context, gl: new Context(created.gl) };
}

/** Makes a surface's context current; false when its canvas cannot take one yet. */
function makeCurrent(surface: Surface | undefined): boolean {
    if (surface === undefined) return false;
    let result: number;
    try {
        result = surface.context.makeCurrent();
    } catch {
        return false;
    }
    if (result === GLContext.CONTEXT_NOT_CURRENT) return false;
    current = surface.gl;
    return true;
}

function dropSurface(surface: Surface): void {
    if (current === surface.gl) {
        surface.context.release();
        current = null;
    }
    surface.context.destroy();
    surface.drawable.setRealized(false);
}

// ---- Natives -------------------------------------------------------------------------------

const natives: Record<string, ScriptNative> = {
    'init(Ljava/awt/Canvas;IIIIII)J': (self: object, canvas: object | null, _r: number, _g: number, _b: number, _depth: number, _alpha: number, samples: number) => {
        const surface = createSurface(canvas, samples);
        if (surface === null) return 0n;
        const peer = nextPeer++;
        const handle = nextSurface++;
        instances.set(peer, { surfaces: new Map([[handle, surface]]), surface: handle });
        jniSetField(self, 'peer:J', peer);
        return handle;
    },
    'prepareSurface(Ljava/awt/Canvas;)J': (self: object, canvas: object | null) => {
        const surface = createSurface(canvas, 0);
        if (surface === null) return -1n;
        const handle = nextSurface++;
        instanceOf(self).surfaces.set(handle, surface);
        return handle;
    },
    'setSurface(J)Z': (self: object, handle: bigint) => {
        const instance = instanceOf(self);
        if (!makeCurrent(instance.surfaces.get(handle))) return false;
        instance.surface = handle;
        return true;
    },
    'releaseSurface(Ljava/awt/Canvas;J)V': (self: object, _canvas: object | null, handle: bigint) => {
        const instance = instanceOf(self);
        const surface = instance.surfaces.get(handle);
        if (surface === undefined) return;
        instance.surfaces.delete(handle);
        dropSurface(surface);
    },
    // The drawable follows its canvas's size by itself on the next frame.
    'surfaceResized(J)V': () => {},
    'attachPeer()Z': (self: object) => {
        const instance = instanceOf(self);
        return makeCurrent(instance.surfaces.get(instance.surface));
    },
    'detachPeer()V': (self: object) => {
        const surface = instanceOf(self).surfaces.get(instanceOf(self).surface);
        if (surface !== undefined && current === surface.gl) {
            surface.context.release();
            current = null;
        }
    },
    'swapBuffers()V': (self: object) => {
        const instance = instanceOf(self);
        instance.surfaces.get(instance.surface)?.drawable.swapBuffers();
    },
    // The browser paces frames itself.
    'setSwapInterval(I)V': () => {},
    'release()V': (self: object) => {
        const peer = jniGetField<bigint>(self, 'peer:J');
        const instance = instances.get(peer);
        if (instance === undefined) return;
        for (const surface of instance.surfaces.values()) dropSurface(surface);
        instances.delete(peer);
        jniSetField(self, 'peer:J', 0n);
    },
    // No pbuffers: the client renders offscreen through framebuffer objects instead.
    'arePbuffersAvailable()Z': () => false,
    'createPbuffer(II)J': () => 0n,
    'setPbuffer(J)V': () => {},
    'releasePbuffer(J)V': () => {},
    'glMapBufferARB(II)J': (_cls: unknown, target: number) => gl().mapBuffer(target),
    'glUnmapBufferARB(I)Z': (_cls: unknown, target: number) => gl().unmapBuffer(target),
};

/** The number of parameters in a method descriptor. */
function arity(descriptor: string): number {
    let n = 0;
    for (let i = 1; descriptor[i] !== ')'; i++) {
        while (descriptor[i] === '[') i++;
        if (descriptor[i] === 'L') i = descriptor.indexOf(';', i);
        n++;
    }
    return n;
}

type GlMethod = (this: Context, ...args: any[]) => unknown;

/** A static gl* native as a call of the current context's method, without rest arguments. */
function forwarder(method: GlMethod, n: number): ScriptNative {
    switch (n) {
        case 0:
            return () => method.call(gl());
        case 1:
            return (_cls: unknown, a: unknown) => method.call(gl(), a);
        case 2:
            return (_cls: unknown, a: unknown, b: unknown) => method.call(gl(), a, b);
        case 3:
            return (_cls: unknown, a: unknown, b: unknown, c: unknown) => method.call(gl(), a, b, c);
        case 4:
            return (_cls: unknown, a: unknown, b: unknown, c: unknown, d: unknown) => method.call(gl(), a, b, c, d);
        default:
            return (_cls: unknown, ...args: unknown[]) => method.apply(gl(), args);
    }
}

export const OpenGL: ScriptClass = {
    natives,
    /** Every other native is a GL call of the same name on the current context. */
    resolve(name: string, descriptor: string): ScriptNative | null {
        if (!name.startsWith('gl')) return null;
        const method = (Context.prototype as unknown as Record<string, unknown>)[name];
        return typeof method === 'function' ? forwarder(method as GlMethod, arity(descriptor)) : null;
    },
};

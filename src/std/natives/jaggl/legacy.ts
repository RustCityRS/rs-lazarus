// Copied by rs-lazarus from its std/src/natives/jaggl/legacy.ts into the RuneScape 2 (rev 653)
// client (built 2011-06-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Legacy jaggl (RS2 555..578): `jaggl/context`, `jaggl/opengl`, and `jaggl/X11/dri`.
//
// In 555..578 Jagex split the binding into an instance-based `jaggl/context` (which manages the
// native pixel format and GL context) and `jaggl/opengl` (whose gl* methods are instance methods
// delegating buffer/array overloads to `*0` direct-NIO and `*1` heap-array native helpers with a
// trailing byte offset). All rendering shares the WebGPU GL driver (`Context` / `createSurface`)
// from `OpenGL.ts`.

import Buffer from '../../java/nio/Buffer';
import ByteBuffer from '../../java/nio/ByteBuffer';
import { bufferByteView } from '../../java/nio/BufferBytes';
import { jniGetField, jniSetField, type ScriptClass, type ScriptNative } from '../../jvm/jni';
import {
    arity,
    Context,
    createSurface,
    dropSurface,
    getCurrentContext,
    makeCurrent,
    releaseCurrentContext,
    type Surface,
} from './OpenGL';

// ---- Context peers (`jaggl/context` <-> `jaggl/opengl`) ------------------------------------

interface LegacyPeer {
    canvas: object | null;
    samples: number;
    alphaBits: number;
    surface: Surface | null;
    glObject: object | null;
    lastError: number;
}

const peers = new Map<bigint, LegacyPeer>();
let nextPeerId = 1n;

function peerOf(self: object): LegacyPeer | undefined {
    return peers.get(jniGetField<bigint>(self, 'nativeid:J'));
}

function glFor(self: object): Context {
    const surface = peerOf(self)?.surface;
    if (surface !== null && surface !== undefined) return surface.gl;
    const cur = getCurrentContext();
    if (cur !== null) return cur;
    throw new Error('RuntimeException: no current jaggl context');
}

// ---- Byte-offset buffer / typed-array marshaling for `*0` (direct) and `*1` (heap) ---------

function asBytes(data: unknown, byteOffset: number): Uint8Array | null {
    if (data === null || data === undefined) return null;
    if (data instanceof Buffer) {
        const all = bufferByteView(data, 0, data.capacity());
        return byteOffset === 0 ? all : all.subarray(byteOffset);
    }
    if (ArrayBuffer.isView(data)) {
        const all = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        return byteOffset === 0 ? all : all.subarray(byteOffset);
    }
    return null;
}

function asByteBuffer(data: unknown, byteOffset: number): ByteBuffer | null {
    if (data === null || data === undefined) return null;
    if (data instanceof Buffer) {
        if (data instanceof ByteBuffer && byteOffset === data.position()) return data;
        const all = bufferByteView(data, 0, data.capacity());
        return ByteBuffer.wrap(all, byteOffset, all.byteLength - byteOffset);
    }
    if (ArrayBuffer.isView(data)) {
        const all = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        return ByteBuffer.wrap(all, byteOffset, all.byteLength - byteOffset);
    }
    return null;
}

/** Views `data` at `byteOffset` as `(Int32Array, elementOffset)` for both reads and in-place writes. */
function asInt32(data: unknown, byteOffset: number): [Int32Array, number] | null {
    if (data === null || data === undefined) return null;
    if (data instanceof Int32Array && (byteOffset & 3) === 0) {
        return [data, byteOffset >>> 2];
    }
    const bytes = asBytes(data, byteOffset);
    if (bytes === null) return null;
    if ((bytes.byteOffset & 3) === 0) {
        return [new Int32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength >>> 2), 0];
    }
    const copy = bytes.slice();
    return [new Int32Array(copy.buffer, 0, copy.byteLength >>> 2), 0];
}

/** Views `data` at `byteOffset` as `(Float32Array, elementOffset)` for both reads and in-place writes. */
function asFloat32(data: unknown, byteOffset: number): [Float32Array, number] | null {
    if (data === null || data === undefined) return null;
    if (data instanceof Float32Array && (byteOffset & 3) === 0) {
        return [data, byteOffset >>> 2];
    }
    const bytes = asBytes(data, byteOffset);
    if (bytes === null) return null;
    if ((bytes.byteOffset & 3) === 0) {
        return [new Float32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength >>> 2), 0];
    }
    const copy = bytes.slice();
    return [new Float32Array(copy.buffer, 0, copy.byteLength >>> 2), 0];
}

// ---- jaggl/context -------------------------------------------------------------------------

const contextNatives: Record<string, ScriptNative> = {
    'init(Ljaggl/opengl;)V': (self: object, glObj: object | null) => {
        const id = nextPeerId++;
        peers.set(id, {
            canvas: null,
            samples: 0,
            alphaBits: 8,
            surface: null,
            glObject: glObj,
            lastError: 0,
        });
        jniSetField(self, 'nativeid:J', id);
        if (glObj !== null) {
            jniSetField(glObj, 'nativeid:J', id);
        }
    },
    'choosePixelFormat0(Ljava/awt/Component;)Z': (self: object, canvas: object | null) => {
        const peer = peerOf(self);
        if (peer === undefined || canvas === null) return false;
        peer.canvas = canvas;
        peer.samples = 0;
        peer.alphaBits = 8;
        peer.lastError = 0;
        return true;
    },
    'choosePixelFormat1(Ljava/awt/Component;II)Z': (self: object, canvas: object | null, samples: number, alphaBits: number) => {
        const peer = peerOf(self);
        if (peer === undefined || canvas === null) return false;
        peer.canvas = canvas;
        peer.samples = samples;
        peer.alphaBits = alphaBits > 0 ? alphaBits : 8;
        peer.lastError = 0;
        return true;
    },
    'createContext()Z': (self: object) => {
        const peer = peerOf(self);
        if (peer === undefined || peer.canvas === null) return false;
        if (peer.surface !== null) {
            dropSurface(peer.surface);
            peer.surface = null;
        }
        const surface = createSurface(peer.canvas, peer.samples);
        if (surface === null) {
            peer.lastError = 1;
            return false;
        }
        peer.surface = surface;
        peer.lastError = 0;
        return true;
    },
    'makeCurrent1()Z': (self: object) => {
        const peer = peerOf(self);
        if (peer === undefined || peer.surface === null) return false;
        return makeCurrent(peer.surface);
    },
    'releaseContext()Z': (self: object) => {
        const peer = peerOf(self);
        if (peer === undefined) return false;
        releaseCurrentContext(peer.surface);
        return true;
    },
    'swapBuffers()Z': (self: object) => {
        const peer = peerOf(self);
        if (peer === undefined || peer.surface === null) return false;
        peer.surface.drawable.swapBuffers();
        return true;
    },
    'setSwapInterval(I)V': () => {},
    'getAlphaBits()I': (self: object) => peerOf(self)?.alphaBits ?? 8,
    'getExtensionsString()Ljava/lang/String;': () => 'WGL_ARB_multisample WGL_EXT_swap_control',
    'getLastError()I': (self: object) => peerOf(self)?.lastError ?? 0,
    'deleteContext()Z': (self: object) => {
        const peer = peerOf(self);
        if (peer === undefined) return false;
        if (peer.surface !== null) {
            dropSurface(peer.surface);
            peer.surface = null;
        }
        return true;
    },
    'destroy()Z': (self: object) => {
        const id = jniGetField<bigint>(self, 'nativeid:J');
        const peer = peers.get(id);
        if (peer !== undefined) {
            if (peer.surface !== null) {
                dropSurface(peer.surface);
                peer.surface = null;
            }
            if (peer.glObject !== null) {
                jniSetField(peer.glObject, 'nativeid:J', 0n);
            }
            peers.delete(id);
        }
        jniSetField(self, 'nativeid:J', 0n);
        return true;
    },
};

export const LegacyContext: ScriptClass = { natives: contextNatives };

// ---- jaggl/X11/dri -------------------------------------------------------------------------

export const LegacyX11Dri: ScriptClass = {
    natives: {
        'open(Ljava/lang/String;)Z': () => false,
        'close()Z': () => true,
    },
};

// ---- jaggl/opengl --------------------------------------------------------------------------

const bufferData = (self: object, target: number, size: number, data: unknown, usage: number, byteOffset: number): void => {
    const ctx = glFor(self);
    const bytes = asBytes(data, byteOffset);
    ctx.glBufferDataARBub(target, size, bytes, 0, usage);
};

const bufferSubData = (self: object, target: number, offset: number, size: number, data: unknown, byteOffset: number): void => {
    const ctx = glFor(self);
    const bytes = asBytes(data, byteOffset);
    if (bytes !== null) {
        ctx.glBufferSubDataARBub(target, offset, size, bytes, 0);
    }
};

const texImage1D = (self: object, target: number, level: number, internalFormat: number, width: number, border: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glTexImage1D(target, level, internalFormat, width, border, format, type, asByteBuffer(data, byteOffset));
};

const texImage2D = (self: object, target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glTexImage2D(Context.target(target), level, internalFormat, width, height, border, format, type, asByteBuffer(data, byteOffset));
};

const texImage3D = (self: object, target: number, level: number, internalFormat: number, width: number, height: number, depth: number, border: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glTexImage3D(target, level, internalFormat, width, height, depth, border, format, type, asByteBuffer(data, byteOffset));
};

const texSubImage2D = (self: object, target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glTexSubImage2D(Context.target(target), level, xoffset, yoffset, width, height, format, type, asByteBuffer(data, byteOffset));
};

const drawPixels = (self: object, width: number, height: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glDrawPixels(width, height, format, type, asByteBuffer(data, byteOffset));
};

const readPixels = (self: object, x: number, y: number, width: number, height: number, format: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glReadPixels(x, y, width, height, format, type, asByteBuffer(data, byteOffset));
};

const vertexPointerBuf = (self: object, size: number, type: number, stride: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glVertexPointer(size, type, stride, asByteBuffer(data, byteOffset));
};

const normalPointerBuf = (self: object, type: number, stride: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glNormalPointer(type, stride, asByteBuffer(data, byteOffset));
};

const colorPointerBuf = (self: object, size: number, type: number, stride: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glColorPointer(size, type, stride, asByteBuffer(data, byteOffset));
};

const texCoordPointerBuf = (self: object, size: number, type: number, stride: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glTexCoordPointer(size, type, stride, asByteBuffer(data, byteOffset));
};

const drawElementsBuf = (self: object, mode: number, count: number, type: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glDrawElements(mode, count, type, asByteBuffer(data, byteOffset));
};

const interleavedArraysBuf = (self: object, format: number, stride: number, data: unknown, byteOffset: number): void => {
    glFor(self).driver.glInterleavedArrays(format, stride, asByteBuffer(data, byteOffset));
};

const multMatrixfBuf = (self: object, data: unknown, byteOffset: number): void => {
    const v = asFloat32(data, byteOffset);
    if (v !== null) glFor(self).glMultMatrixf(v[0], v[1]);
};

const normal3fvBuf = (self: object, data: unknown, byteOffset: number): void => {
    const v = asFloat32(data, byteOffset);
    if (v !== null) glFor(self).glNormal3f(v[0][v[1]], v[0][v[1] + 1], v[0][v[1] + 2]);
};

const programLocalParameter4fvBuf = (self: object, target: number, index: number, data: unknown, byteOffset: number): void => {
    const v = asFloat32(data, byteOffset);
    if (v !== null) glFor(self).glProgramLocalParameter4fvARB(target, index, v[0], v[1]);
};

const getFloatvBuf = (self: object, pname: number, data: unknown, byteOffset: number): void => {
    const v = asFloat32(data, byteOffset);
    if (v !== null) glFor(self).glGetFloatv(pname, v[0], v[1]);
};

const openglNatives: Record<string, ScriptNative> = {
    // 32-bit int ARB shader/program handles (555..578) -> 64-bit WebGpuGL handles
    'glCreateShaderObjectARB(I)I': (self: object, shaderType: number) => Number(glFor(self).glCreateShaderObjectARB(shaderType)) | 0,
    'glCreateProgramObjectARB()I': (self: object) => Number(glFor(self).glCreateProgramObjectARB()) | 0,
    'glCompileShaderARB(I)V': (self: object, shader: number) => glFor(self).glCompileShaderARB(BigInt(shader)),
    'glAttachObjectARB(II)V': (self: object, program: number, shader: number) => glFor(self).glAttachObjectARB(BigInt(program), BigInt(shader)),
    'glDetachObjectARB(II)V': (self: object, program: number, shader: number) => glFor(self).glDetachObjectARB(BigInt(program), BigInt(shader)),
    'glLinkProgramARB(I)V': (self: object, program: number) => glFor(self).glLinkProgramARB(BigInt(program)),
    'glUseProgramObjectARB(I)V': (self: object, program: number) => glFor(self).glUseProgramObjectARB(BigInt(program)),
    'glDeleteObjectARB(I)V': (self: object, obj: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        if (ctx !== null) ctx.glDeleteObjectARB(BigInt(obj));
    },
    'glGetUniformLocation(ILjava/lang/String;)I': (self: object, program: number, name: string) => glFor(self).glGetUniformLocationARB(BigInt(program), name),
    'glUniform1i(II)V': (self: object, location: number, v0: number) => glFor(self).glUniform1iARB(location, v0),
    'glUniform1f(IF)V': (self: object, location: number, v0: number) => glFor(self).glUniform1fARB(location, v0),
    'glUniform3f(IFFF)V': (self: object, location: number, v0: number, v1: number, v2: number) => glFor(self).glUniform3fARB(location, v0, v1, v2),
    'glShaderSourceARB0(IILjava/lang/Object;[II)V': (self: object, shader: number, count: number, strings: Array<string | null> | null, lengths: Int32Array | null, lengthOffset: number) => {
        if (strings === null) return;
        let combined = '';
        for (let i = 0; i < count; i++) {
            const s = strings[i] ?? '';
            const len = lengths !== null ? lengths[lengthOffset + i] : -1;
            combined += len >= 0 && len < s.length ? s.slice(0, len) : s;
        }
        glFor(self).glShaderSourceARB(BigInt(shader), combined);
    },
    'glGetInfoLogARB1(IILjava/lang/Object;I[BI)V': (self: object, obj: number, maxLength: number, lengthData: unknown, lengthOffset: number, infoLog: Int8Array | null, infoLogScaledOffset: number) => {
        if (infoLog === null) return;
        const lengthArr = lengthData instanceof Int32Array ? lengthData : new Int32Array(1);
        glFor(self).glGetInfoLogARB(BigInt(obj), maxLength, lengthArr, lengthOffset, infoLog, infoLogScaledOffset >>> 2);
    },
    'glGetObjectParameterivARB1(IILjava/lang/Object;I)V': (self: object, obj: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGetObjectParameterivARB(BigInt(obj), pname, v[0], v[1]);
    },
    'glProgramStringARB(IIILjava/lang/String;)V': (self: object, target: number, format: number, len: number, str: string | null) => {
        glFor(self).driver.glProgramStringARB(target, format, len, str);
    },

    // Blend / color / point / interleaved extensions
    'glBlendEquation(I)V': (self: object, mode: number) => glFor(self).driver.glBlendEquation(mode),
    'glBlendFuncSeparateEXT(IIII)V': (self: object, srcRgb: number, dstRgb: number, srcAlpha: number, dstAlpha: number) =>
        glFor(self).driver.glBlendFuncSeparate(srcRgb, dstRgb, srcAlpha, dstAlpha),
    'glColor4us(SSSS)V': (self: object, r: number, g: number, b: number, a: number) =>
        glFor(self).glColor4f((r & 0xffff) / 65535, (g & 0xffff) / 65535, (b & 0xffff) / 65535, (a & 0xffff) / 65535),
    'glColor4fv1(Ljava/lang/Object;I)V': (self: object, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glColor4f(v[0][v[1]], v[0][v[1] + 1], v[0][v[1] + 2], v[0][v[1] + 3]);
    },
    'glPointParameterfARB(IF)V': (self: object, pname: number, param: number) => glFor(self).driver.glPointParameterfARB(pname, param),
    'glPointParameterfvARB1(ILjava/lang/Object;I)V': (self: object, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).driver.glPointParameterfvARB(pname, v[0], v[1]);
    },
    'glInterleavedArrays(IIJ)V': (self: object, format: number, stride: number, pointer: bigint) =>
        glFor(self).driver.glInterleavedArrays(format, stride, pointer),
    'glInterleavedArrays0(IILjava/lang/Object;I)V': interleavedArraysBuf,
    'glInterleavedArrays1(IILjava/lang/Object;I)V': interleavedArraysBuf,

    // Buffer object & vertex array `*0` / `*1` pairs
    'glBufferDataARB0(IILjava/lang/Object;II)V': bufferData,
    'glBufferDataARB1(IILjava/lang/Object;II)V': bufferData,
    'glBufferSubDataARB0(IIILjava/lang/Object;I)V': bufferSubData,
    'glBufferSubDataARB1(IIILjava/lang/Object;I)V': bufferSubData,
    'glVertexPointer0(IIILjava/lang/Object;I)V': vertexPointerBuf,
    'glVertexPointer1(IIILjava/lang/Object;I)V': vertexPointerBuf,
    'glNormalPointer0(IILjava/lang/Object;I)V': normalPointerBuf,
    'glNormalPointer1(IILjava/lang/Object;I)V': normalPointerBuf,
    'glColorPointer0(IIILjava/lang/Object;I)V': colorPointerBuf,
    'glColorPointer1(IIILjava/lang/Object;I)V': colorPointerBuf,
    'glTexCoordPointer0(IIILjava/lang/Object;I)V': texCoordPointerBuf,
    'glTexCoordPointer1(IIILjava/lang/Object;I)V': texCoordPointerBuf,
    'glDrawElements0(IIILjava/lang/Object;I)V': drawElementsBuf,
    'glDrawElements1(IIILjava/lang/Object;I)V': drawElementsBuf,

    // Textures & pixels `*0` / `*1` pairs
    'glTexImage1D0(IIIIIIILjava/lang/Object;I)V': texImage1D,
    'glTexImage1D1(IIIIIIILjava/lang/Object;I)V': texImage1D,
    'glTexImage2D0(IIIIIIIILjava/lang/Object;I)V': texImage2D,
    'glTexImage2D1(IIIIIIIILjava/lang/Object;I)V': texImage2D,
    'glTexImage3D0(IIIIIIIIILjava/lang/Object;I)V': texImage3D,
    'glTexImage3D1(IIIIIIIIILjava/lang/Object;I)V': texImage3D,
    'glTexSubImage2D0(IIIIIIIILjava/lang/Object;I)V': texSubImage2D,
    'glTexSubImage2D1(IIIIIIIILjava/lang/Object;I)V': texSubImage2D,
    'glDrawPixels0(IIIILjava/lang/Object;I)V': drawPixels,
    'glDrawPixels1(IIIILjava/lang/Object;I)V': drawPixels,
    'glReadPixels0(IIIIIILjava/lang/Object;I)V': readPixels,
    'glReadPixels1(IIIIIILjava/lang/Object;I)V': readPixels,

    // Gen / Delete / Queries / Matrices / Fixed-function vector `*0` / `*1` helpers
    'glGenBuffersARB1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGenBuffersARB(n, v[0], v[1]);
    },
    'glDeleteBuffersARB1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        const v = asInt32(data, byteOffset);
        if (ctx !== null && v !== null) ctx.glDeleteBuffersARB(n, v[0], v[1]);
    },
    'glGenTextures1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGenTextures(n, v[0], v[1]);
    },
    'glDeleteTextures1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        const v = asInt32(data, byteOffset);
        if (ctx !== null && v !== null) ctx.glDeleteTextures(n, v[0], v[1]);
    },
    'glGenProgramsARB1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).driver.glGenProgramsARB(n, v[0], v[1]);
    },
    'glDeleteProgramsARB1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        const v = asInt32(data, byteOffset);
        if (ctx !== null && v !== null) ctx.driver.glDeleteProgramsARB(n, v[0], v[1]);
    },
    'glGenFramebuffersEXT1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGenFramebuffersEXT(n, v[0], v[1]);
    },
    'glDeleteFramebuffersEXT1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        const v = asInt32(data, byteOffset);
        if (ctx !== null && v !== null) ctx.glDeleteFramebuffersEXT(n, v[0], v[1]);
    },
    'glGenRenderbuffersEXT1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGenRenderbuffersEXT(n, v[0], v[1]);
    },
    'glDeleteRenderbuffersEXT1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
        const v = asInt32(data, byteOffset);
        if (ctx !== null && v !== null) ctx.glDeleteRenderbuffersEXT(n, v[0], v[1]);
    },
    'glDrawBuffersARB1(ILjava/lang/Object;I)V': (self: object, n: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glDrawBuffersARB(n, v[0], v[1]);
    },
    'glGetIntegerv1(ILjava/lang/Object;I)V': (self: object, pname: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGetIntegerv(pname, v[0], v[1]);
    },
    'glGetBooleanv1(ILjava/lang/Object;I)V': (self: object, pname: number, data: unknown, byteOffset: number) => {
        const bytes = asBytes(data, byteOffset);
        if (bytes === null || bytes.length === 0) return;
        const tmp = new Int32Array(1);
        glFor(self).glGetIntegerv(pname, tmp, 0);
        bytes[0] = tmp[0] !== 0 ? 1 : 0;
    },
    'glGetFloatv0(ILjava/lang/Object;I)V': getFloatvBuf,
    'glGetFloatv1(ILjava/lang/Object;I)V': getFloatvBuf,
    'glGetProgramivARB1(IILjava/lang/Object;I)V': (self: object, target: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).glGetProgramivARB(target, pname, v[0], v[1]);
    },
    'glGetTexLevelParameteriv1(IIILjava/lang/Object;I)V': (self: object, target: number, level: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asInt32(data, byteOffset);
        if (v !== null) glFor(self).driver.glGetTexLevelParameteriv(Context.target(target), level, pname, v[0], v[1]);
    },
    'glFogfv1(ILjava/lang/Object;I)V': (self: object, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glFogfv(pname, v[0], v[1]);
    },
    'glLightfv1(IILjava/lang/Object;I)V': (self: object, light: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glLightfv(light, pname, v[0], v[1]);
    },
    'glLightModelfv1(ILjava/lang/Object;I)V': (self: object, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glLightModelfv(pname, v[0], v[1]);
    },
    'glMaterialfv1(IILjava/lang/Object;I)V': (self: object, face: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glMaterialfv(face, pname, v[0], v[1]);
    },
    'glLoadMatrixf1(Ljava/lang/Object;I)V': (self: object, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glLoadMatrixf(v[0], v[1]);
    },
    'glMultMatrixf0(Ljava/lang/Object;I)V': multMatrixfBuf,
    'glMultMatrixf1(Ljava/lang/Object;I)V': multMatrixfBuf,
    'glNormal3fv0(Ljava/lang/Object;I)V': normal3fvBuf,
    'glNormal3fv1(Ljava/lang/Object;I)V': normal3fvBuf,
    'glProgramLocalParameter4fvARB0(IILjava/lang/Object;I)V': programLocalParameter4fvBuf,
    'glProgramLocalParameter4fvARB1(IILjava/lang/Object;I)V': programLocalParameter4fvBuf,
    'glTexEnvfv1(IILjava/lang/Object;I)V': (self: object, target: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glTexEnvfv(target, pname, v[0], v[1]);
    },
    'glTexGenfv1(IILjava/lang/Object;I)V': (self: object, coord: number, pname: number, data: unknown, byteOffset: number) => {
        const v = asFloat32(data, byteOffset);
        if (v !== null) glFor(self).glTexGenfv(coord, pname, v[0], v[1]);
    },
};

type GlMethod = (this: Context, ...args: any[]) => unknown;

function instanceForwarder(method: GlMethod, n: number): ScriptNative {
    switch (n) {
        case 0:
            return (self: object) => method.call(glFor(self));
        case 1:
            return (self: object, a: unknown) => method.call(glFor(self), a);
        case 2:
            return (self: object, a: unknown, b: unknown) => method.call(glFor(self), a, b);
        case 3:
            return (self: object, a: unknown, b: unknown, c: unknown) => method.call(glFor(self), a, b, c);
        case 4:
            return (self: object, a: unknown, b: unknown, c: unknown, d: unknown) => method.call(glFor(self), a, b, c, d);
        default:
            return (self: object, ...args: unknown[]) => method.apply(glFor(self), args);
    }
}

export const LegacyOpenGL: ScriptClass = {
    natives: openglNatives,
    resolve(name: string, descriptor: string): ScriptNative | null {
        if (!name.startsWith('gl')) return null;
        const method = (Context.prototype as unknown as Record<string, unknown>)[name];
        if (typeof method !== 'function') return null;
        if (name.startsWith('glDelete')) {
            return (self: object, ...args: unknown[]) => {
                const ctx = peerOf(self)?.surface?.gl ?? getCurrentContext();
                if (ctx !== null) (method as GlMethod).apply(ctx, args);
            };
        }
        return instanceForwarder(method as GlMethod, arity(descriptor));
    },
};

// Copied by rs-lazarus from its std/src/natives/jaggl/OpenGLContext.ts into the RuneScape 2 (rev
// 564) client (built 2009-09-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// One jaggl context's GL calls over the WebGPU GL driver, ported from client-ts (branch 647)
// src/jaggl/OpenGL.ts. `OpenGL.ts` owns the surfaces and contexts, and extends this with the calls
// that take native addresses.

import { arrayPutI32, requireNonNull } from '../../jvm';
import type { GraphicsDriver } from '../../gpu';
import ByteBuffer from '../../java/nio/ByteBuffer';
import FloatBuffer from '../../java/nio/FloatBuffer';
import IntBuffer from '../../java/nio/IntBuffer';

interface GraphicsDriverGlExtensions {
    glTexSubImage2D?(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: unknown): void;
    glGenFramebuffersEXT?(n: number, ids: Int32Array, offset: number): void;
    glDeleteFramebuffersEXT?(n: number, ids: Int32Array, offset: number): void;
    glBindFramebufferEXT?(target: number, framebuffer: number): void;
    glFramebufferTexture2DEXT?(target: number, attachment: number, textarget: number, texture: number, level: number): void;
    glFramebufferTexture3DEXT?(target: number, attachment: number, textarget: number, texture: number, level: number, zoffset: number): void;
    glFramebufferRenderbufferEXT?(target: number, attachment: number, renderbuffertarget: number, renderbuffer: number): void;
    glCheckFramebufferStatusEXT?(target: number): number;
    glBlitFramebufferEXT?(srcX0: number, srcY0: number, srcX1: number, srcY1: number, dstX0: number, dstY0: number, dstX1: number, dstY1: number, mask: number, filter: number): void;
    glCopyTexImage2D?(target: number, level: number, internalFormat: number, x: number, y: number, width: number, height: number, border: number): void;
    glCopyTexSubImage2D?(target: number, level: number, xoffset: number, yoffset: number, x: number, y: number, width: number, height: number): void;
    glCopyTexSubImage3D?(target: number, level: number, xoffset: number, yoffset: number, zoffset: number, x: number, y: number, width: number, height: number): void;
    glTexSubImage2Di?(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void;
    glTexSubImage2Dub?(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Uint8Array | Int8Array, offset: number): void;
    glTexSubImage2Df?(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Float32Array, offset: number): void;
    glGenerateMipmapEXT?(target: number): void;
    glGenRenderbuffersEXT?(n: number, ids: Int32Array, offset: number): void;
    glDeleteRenderbuffersEXT?(n: number, ids: Int32Array, offset: number): void;
    glBindRenderbufferEXT?(target: number, renderbuffer: number): void;
    glRenderbufferStorageEXT?(target: number, internalFormat: number, width: number, height: number): void;
    glRenderbufferStorageMultisampleEXT?(target: number, samples: number, internalFormat: number, width: number, height: number): void;
    glCreateShaderObjectARB?(shaderType: number): bigint;
    glShaderSourceARB?(shader: bigint, source: string): void;
    glShaderSourceRawARB?(shader: bigint, source: Uint8Array | Int8Array): void;
    glCompileShaderARB?(shader: bigint): void;
    glCreateProgramObjectARB?(): bigint;
    glAttachObjectARB?(program: bigint, shader: bigint): void;
    glDetachObjectARB?(program: bigint, shader: bigint): void;
    glLinkProgramARB?(program: bigint): void;
    glUseProgramObjectARB?(program: bigint): void;
    glDeleteObjectARB?(obj: bigint): void;
    glGetObjectParameterivARB?(obj: bigint, pname: number, params: Int32Array, offset: number): void;
    glGetInfoLogARB?(obj: bigint, maxLength: number, length: Int32Array, lengthOffset: number, infoLog: Uint8Array | Int8Array, infoLogOffset: number): void;
    glGetUniformLocationARB?(program: bigint, name: string): number;
    glUniform1iARB?(location: number, v0: number): void;
    glUniform1fARB?(location: number, v0: number): void;
    glUniform2fARB?(location: number, v0: number, v1: number): void;
    glUniform3fARB?(location: number, v0: number, v1: number, v2: number): void;
    glUniform4fARB?(location: number, v0: number, v1: number, v2: number, v3: number): void;
    glUniformMatrix2fvARB?(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void;
    glUniformMatrix3fvARB?(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void;
    glUniformMatrix4fvARB?(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void;
    glDrawBuffer?(mode: number): void;
    glDrawBuffersARB?(n: number, bufs: Int32Array, offset: number): void;
    glReadBuffer?(mode: number): void;
    glReadPixelsi?(x: number, y: number, width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void;
    glReadPixelsub?(x: number, y: number, width: number, height: number, format: number, type: number, pixels: Uint8Array | Int8Array, offset: number): void;
    glLineWidth?(width: number): void;
    glFinish?(): void;
    glFlush?(): void;
    glVertex2i?(x: number, y: number): void;
    glVertex3f?(x: number, y: number, z: number): void;
    glTexParameterf?(target: number, pname: number, param: number): void;
    glDeleteTextures?(n: number, textures: Int32Array | null, offset: number): void;
    glDeleteProgramsARB?(n: number, ids: Int32Array | null, offset: number): void;
    glGetProgramivARB?(target: number, pname: number, params: Int32Array, offset: number): void;
    glGetString?(name: number): string | null;
    glGetError?(): number;
    glDepthFunc?(func: number): void;
    glAlphaFunc?(func: number, ref: number): void;
    glCullFace?(mode: number): void;
    glShadeModel?(mode: number): void;
    glClearDepth?(depth: number): void;
    glColorMaterial?(face: number, mode: number): void;
    glMaterialfv?(face: number, pname: number, params: Float32Array, offset: number): void;
    glHint?(target: number, mode: number): void;
    glPointSize?(size: number): void;
    glPolygonMode?(face: number, mode: number): void;
    glPushAttrib?(mask: number): void;
    glPopAttrib?(): void;
    glFrustum?(left: number, right: number, bottom: number, top: number, zNear: number, zFar: number): void;
    glFogi?(pname: number, param: number): void;
    glClientActiveTexture?(texture: number): void;
    glEnableClientState?(array: number): void;
    glDisableClientState?(array: number): void;
    glVertexPointer?(size: number, type: number, stride: number, pointer: bigint): void;
    glNormalPointer?(type: number, stride: number, pointer: bigint): void;
    glColorPointer?(size: number, type: number, stride: number, pointer: bigint): void;
    glTexCoordPointer?(size: number, type: number, stride: number, pointer: bigint): void;
    glBufferDataARBa?(target: number, size: number, address: bigint, usage: number): void;
    glBufferSubDataARBa?(target: number, offset: number, size: number, address: bigint): void;
    glBufferDataARBBytes?(target: number, size: number, bytes: Uint8Array | Int8Array | null, offset: number, usage: number): void;
    glBufferSubDataARBBytes?(target: number, start: number, size: number, bytes: Uint8Array | Int8Array, offset: number): void;
    glCopyPixels?(x: number, y: number, width: number, height: number, type: number): void;
    glRasterPos2i?(x: number, y: number): void;
    glGetFloatv?(pname: number, params: Float32Array, offset: number): void;
    glNormal3f?(nx: number, ny: number, nz: number): void;
    glPixelTransferf?(pname: number, param: number): void;
    glTexCoord3f?(s: number, t: number, r: number): void;
    glTexCoord3i?(s: number, t: number, r: number): void;
    glMultiTexCoord3i?(target: number, s: number, t: number, r: number): void;
    glGetTexImagei?(target: number, level: number, format: number, type: number, pixels: Int32Array, offset: number): void;
}

// The GL calls of 647 jaggl/OpenGL for one context, forwarded to the WebGPU driver.
export default class OpenGLContext {
    private static readonly unsignedByteScale = Math.fround(1 / 255);


    private readonly programName = new Int32Array(1);
    private nextTextureId: number = 1;
    private nextBufferId: number = 1;
    private nextProgramId: number = 1;
    private nextListId: number = 1;
    private nextFboId: number = 1;
    private nextRboId: number = 1;
    private nextShaderHandle: bigint = 1n;
    private extensionStringOverride: string | null = null;
    private vendorStringOverride: string | null = null;
    private rendererStringOverride: string | null = null;
    private versionStringOverride: string | null = null;
    private maxTextureUnitsOverride: number | null = null;
    commandLog: string[] | null = null;
    private readonly device: GraphicsDriver | null;
    private readonly hasBufferBytes: boolean;

    constructor(device?: GraphicsDriver) {
        this.device = device ?? null;
        this.hasBufferBytes = device !== undefined && 'glBufferDataARBBytes' in device && 'glBufferSubDataARBBytes' in device;
    }

    private record(entry: string): void {
        if (this.commandLog !== null) {
            this.commandLog.push(entry);
        }
    }

    private getExt(): GraphicsDriverGlExtensions {
        return this.device as unknown as GraphicsDriverGlExtensions;
    }

    setExtensionString(extensions: string | null): void {
        this.extensionStringOverride = extensions;
    }

    setDriverInfo(vendor: string | null, renderer: string | null, version: string | null, maxTextureUnits?: number): void {
        this.vendorStringOverride = vendor;
        this.rendererStringOverride = renderer;
        this.versionStringOverride = version;
        if (maxTextureUnits !== undefined) {
            this.maxTextureUnitsOverride = maxTextureUnits | 0;
        }
    }

    // 647 jaggl/OpenGL.glGetString(I)Ljava/lang/String; / OpenGL.glGetString
    glGetString(name: number): string | null {
        if (name === 7936 && this.vendorStringOverride !== null) {
            return this.vendorStringOverride;
        }
        if (name === 7937 && this.rendererStringOverride !== null) {
            return this.rendererStringOverride;
        }
        if (name === 7938 && this.versionStringOverride !== null) {
            return this.versionStringOverride;
        }
        if (name === 7939 && this.extensionStringOverride !== null) {
            return this.extensionStringOverride;
        }
        if (this.device !== null && this.getExt().glGetString !== undefined) {
            return requireNonNull(this.getExt().glGetString).call(this.device, name);
        }
        if (name === 7936) {
            return 'WebGPU';
        }
        if (name === 7937) {
            return 'WebGPU GLX';
        }
        if (name === 7938) {
            return '2.1 WebGPU';
        }
        if (name === 7939) {
            return 'GL_ARB_multitexture GL_ARB_texture_env_combine GL_ARB_vertex_buffer_object GL_ARB_multisample GL_ARB_texture_cube_map GL_ARB_texture_non_power_of_two GL_EXT_texture3D GL_ARB_vertex_shader GL_ARB_vertex_program GL_ARB_fragment_shader GL_ARB_fragment_program';
        }
        return '';
    }

    // 647 jaggl/OpenGL.glGetError()I / OpenGL.glGetError
    glGetError(): number {
        if (this.device !== null && this.getExt().glGetError !== undefined) {
            return requireNonNull(this.getExt().glGetError).call(this.device);
        }
        return 0;
    }

    // 647 jaggl/OpenGL.glGenProgramARB()I / OpenGL.glGenProgramARB
    glGenProgramARB(): number {
        if (this.device !== null) {
            this.device.glGenProgramsARB(1, this.programName, 0);
            return this.programName[0];
        }
        const id = this.nextProgramId++;
        this.record(`glGenProgramARB()->${id}`);
        return id;
    }

    // 647 jaggl/OpenGL.glDeleteProgramARB(I)V / OpenGL.glDeleteProgramARB
    glDeleteProgramARB(program: number): void {
        this.record(`glDeleteProgramARB(${program})`);
        if (this.device !== null && this.getExt().glDeleteProgramsARB !== undefined) {
            this.programName[0] = program;
            requireNonNull(this.getExt().glDeleteProgramsARB).call(this.device, 1, this.programName, 0);
        }
    }

    // 647 jaggl/OpenGL.glGetProgramivARB(II[II)V / OpenGL.glGetProgramivARB
    glGetProgramivARB(target: number, pname: number, params: Int32Array, offset: number): void {
        if (this.device !== null && this.getExt().glGetProgramivARB !== undefined) {
            requireNonNull(this.getExt().glGetProgramivARB).call(this.device, target, pname, params, offset);
        }
    }

    // 647 jaggl/OpenGL.glColor3f(FFF)V / OpenGL.glColor3f
    glColor3f(red: number, green: number, blue: number): void {
        if (this.device !== null) {
            this.device.glColor4f(red, green, blue, 1);
        } else {
            this.record(`glColor3f(${red},${green},${blue})`);
        }
    }

    // 647 jaggl/OpenGL.glColor4f(FFFF)V / OpenGL.glColor4f
    glColor4f(red: number, green: number, blue: number, alpha: number): void {
        if (this.device !== null) {
            this.device.glColor4f(red, green, blue, alpha);
        } else {
            this.record(`glColor4f(${red},${green},${blue},${alpha})`);
        }
    }

    // 647 jaggl/OpenGL.glTexImage1Dub(IIIIIII[BI)V / OpenGL.glTexImage1Dub
    glTexImage1Dub(target: number, level: number, internalFormat: number, width: number, border: number, format: number, type: number, pixels: Uint8Array | Int8Array | null, offset: number): void {
        if (this.device !== null) {
            this.device.glTexImage1D(target, level, internalFormat, width, border, format, type, pixels === null ? null : ByteBuffer.wrap(pixels, offset, pixels.length - offset));
        } else {
            this.record(`glTexImage1Dub(${target},${level},${internalFormat},${width},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexImage3Dub(IIIIIIIII[BI)V / OpenGL.glTexImage3Dub
    glTexImage3Dub(target: number, level: number, internalFormat: number, width: number, height: number, depth: number, border: number, format: number, type: number, pixels: Uint8Array | Int8Array | null, offset: number): void {
        if (this.device !== null) {
            this.device.glTexImage3D(target, level, internalFormat, width, height, depth, border, format, type, pixels === null ? null : ByteBuffer.wrap(pixels, offset, pixels.length - offset));
        } else {
            this.record(`glTexImage3Dub(${target},${level},${internalFormat},${width},${height},${depth},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glBufferDataARBub(II[BII)V / OpenGL.glBufferDataARBub
    glBufferDataARBub(target: number, size: number, bytes: Uint8Array | Int8Array | null, offset: number, usage: number): void {
        if (this.device !== null) {
            if (this.hasBufferBytes) {
                const fn = this.getExt().glBufferDataARBBytes;
                if (fn !== undefined) {
                    fn.call(this.device, target, size, bytes, offset, usage);
                    return;
                }
            }
            const view = bytes === null ? null : ByteBuffer.wrap(bytes, offset, size);
            this.device.glBufferDataARB(target, size, view, usage);
        } else {
            this.record(`glBufferDataARBub(${target},${size},${usage})`);
        }
    }

    // 647 jaggl/OpenGL.glBufferDataARBa(IIJI)V / OpenGL.glBufferDataARBa
    glBufferDataARBa(target: number, size: number, address: bigint, usage: number): void {
        if (this.device !== null) {
            const ext = this.getExt();
            if (ext.glBufferDataARBa !== undefined) {
                ext.glBufferDataARBa(target, size, address, usage);
            } else {
                this.device.glBufferDataARB(target, size, null, usage);
            }
        } else {
            this.record(`glBufferDataARBa(${target},${size},${usage})`);
        }
    }

    // 647 jaggl/OpenGL.glBufferSubDataARBub(III[BI)V / OpenGL.glBufferSubDataARBub
    glBufferSubDataARBub(target: number, start: number, size: number, bytes: Uint8Array | Int8Array, offset: number): void {
        if (this.device !== null) {
            if (this.hasBufferBytes) {
                const fn = this.getExt().glBufferSubDataARBBytes;
                if (fn !== undefined) {
                    fn.call(this.device, target, start, size, bytes, offset);
                    return;
                }
            }
            const view = ByteBuffer.wrap(bytes, offset, size);
            this.device.glBufferSubDataARB(target, start, size, view);
        } else {
            this.record(`glBufferSubDataARBub(${target},${start},${size})`);
        }
    }

    // 647 jaggl/OpenGL.glBufferSubDataARBa(IIIJ)V / OpenGL.glBufferSubDataARBa
    glBufferSubDataARBa(target: number, offset: number, size: number, address: bigint): void {
        if (this.device !== null) {
            const ext = this.getExt();
            if (ext.glBufferSubDataARBa !== undefined) {
                ext.glBufferSubDataARBa(target, offset, size, address);
            }
        } else {
            this.record(`glBufferSubDataARBa(${target},${offset},${size})`);
        }
    }

    // 647 jaggl/OpenGL.glTexImage2Di(IIIIIIII[II)V / OpenGL.glTexImage2Di
    glTexImage2Di(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Int32Array | null, offset: number): void {
        if (this.device !== null) {
            const data = pixels === null ? null : IntBuffer.wrap(pixels, offset, pixels.length - offset);
            this.device.glTexImage2D(target, level, internalFormat, width, height, border, format, type, data);
        } else {
            this.record(`glTexImage2Di(${target},${level},${internalFormat},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexImage2Df(IIIIIIII[FI)V / OpenGL.glTexImage2Df
    glTexImage2Df(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Float32Array | null, offset: number): void {
        if (this.device !== null) {
            const data = pixels === null ? null : FloatBuffer.wrap(pixels, offset, pixels.length - offset);
            this.device.glTexImage2D(target, level, internalFormat, width, height, border, format, type, data);
        } else {
            this.record(`glTexImage2Df(${target},${level},${internalFormat},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexImage2Dub(IIIIIIII[BI)V / OpenGL.glTexImage2Dub
    glTexImage2Dub(target: number, level: number, internalFormat: number, width: number, height: number, border: number, format: number, type: number, pixels: Uint8Array | Int8Array | null, offset: number): void {
        if (this.device !== null) {
            const view = pixels === null ? null : ByteBuffer.wrap(pixels, offset, pixels.length - offset);
            this.device.glTexImage2D(target, level, internalFormat, width, height, border, format, type, view);
        } else {
            this.record(`glTexImage2Dub(${target},${level},${internalFormat},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexSubImage2Di(IIIIIIII[II)V / OpenGL.glTexSubImage2Di
    glTexSubImage2Di(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void {
        if (this.device !== null) {
            if (this.getExt().glTexSubImage2Di !== undefined) {
                requireNonNull(this.getExt().glTexSubImage2Di).call(this.device, target, level, xoffset, yoffset, width, height, format, type, pixels, offset);
                return;
            }
            if (this.getExt().glTexSubImage2D !== undefined) {
                const data = IntBuffer.wrap(pixels, offset, pixels.length - offset);
                requireNonNull(this.getExt().glTexSubImage2D).call(this.device, target, level, xoffset, yoffset, width, height, format, type, data);
            }
        } else {
            this.record(`glTexSubImage2Di(${target},${level},${xoffset},${yoffset},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexSubImage2Dub(IIIIIIII[BI)V / OpenGL.glTexSubImage2Dub
    glTexSubImage2Dub(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Uint8Array | Int8Array, offset: number): void {
        if (this.device !== null) {
            if (this.getExt().glTexSubImage2Dub !== undefined) {
                requireNonNull(this.getExt().glTexSubImage2Dub).call(this.device, target, level, xoffset, yoffset, width, height, format, type, pixels, offset);
                return;
            }
            if (this.getExt().glTexSubImage2D !== undefined) {
                const view = ByteBuffer.wrap(pixels, offset, pixels.length - offset);
                requireNonNull(this.getExt().glTexSubImage2D).call(this.device, target, level, xoffset, yoffset, width, height, format, type, view);
            }
        } else {
            this.record(`glTexSubImage2Dub(${target},${level},${xoffset},${yoffset},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glTexSubImage2Df(IIIIIIII[FI)V / OpenGL.glTexSubImage2Df
    glTexSubImage2Df(target: number, level: number, xoffset: number, yoffset: number, width: number, height: number, format: number, type: number, pixels: Float32Array, offset: number): void {
        if (this.device !== null) {
            if (this.getExt().glTexSubImage2Df !== undefined) {
                requireNonNull(this.getExt().glTexSubImage2Df).call(this.device, target, level, xoffset, yoffset, width, height, format, type, pixels, offset);
                return;
            }
            if (this.getExt().glTexSubImage2D !== undefined) {
                const data = FloatBuffer.wrap(pixels, offset, pixels.length - offset);
                requireNonNull(this.getExt().glTexSubImage2D).call(this.device, target, level, xoffset, yoffset, width, height, format, type, data);
            }
        } else {
            this.record(`glTexSubImage2Df(${target},${level},${xoffset},${yoffset},${width},${height},${format},${type})`);
        }
    }

    // 647 jaggl/OpenGL.glProgramStringARB(IILjava/lang/String;)V / OpenGL.glProgramStringARB
    glProgramStringARB(target: number, format: number, source: string): void {
        if (this.device !== null) {
            this.device.glProgramStringARB(target, format, source.length, source);
        } else {
            this.record(`glProgramStringARB(${target},${format})`);
        }
    }

    // 647 jaggl/OpenGL.glDrawArrays(III)V / OpenGL.glDrawArrays
    glDrawArrays(mode: number, first: number, count: number): void {
        if (this.device !== null) {
            if (this.device.glDrawArrays !== undefined) {
                this.device.glDrawArrays(mode, first, count);
            } else {
                requireNonNull(this.device.glDrawArrays);
            }
        } else {
            this.record(`glDrawArrays(${mode},${first},${count})`);
        }
    }

    // 647 jaggl/OpenGL.glDrawElements(IIIJ)V / OpenGL.glDrawElements
    glDrawElements(mode: number, count: number, type: number, address: bigint): void {
        if (this.device !== null) {
            this.device.glDrawElements(mode, count, type, address);
        } else {
            this.record(`glDrawElements(${mode},${count},${type},${address})`);
        }
    }

    // 647 jaggl/OpenGL.glBegin(I)V / OpenGL.glBegin
    glBegin(mode: number): void {
        if (this.device !== null) {
            this.device.glBegin(mode);
        } else {
            this.record(`glBegin(${mode})`);
        }
    }

    // 647 jaggl/OpenGL.glBindBufferARB(II)V / OpenGL.glBindBufferARB
    glBindBufferARB(target: number, buffer: number): void {
        if (this.device !== null) {
            this.device.glBindBufferARB(target, buffer);
        } else {
            this.record(`glBindBufferARB(${target},${buffer})`);
        }
    }

    // 647 jaggl/OpenGL.glBindProgramARB(II)V / OpenGL.glBindProgramARB
    glBindProgramARB(target: number, program: number): void {
        if (this.device !== null) {
            this.device.glBindProgramARB(target, program);
        } else {
            this.record(`glBindProgramARB(${target},${program})`);
        }
    }

    // 647 jaggl/OpenGL.glBindTexture(II)V / OpenGL.glBindTexture
    glBindTexture(target: number, texture: number): void {
        if (this.device !== null) {
            this.device.glBindTexture(target, texture);
        } else {
            this.record(`glBindTexture(${target},${texture})`);
        }
    }

    // 647 jaggl/OpenGL.glCallList(I)V / OpenGL.glCallList
    glCallList(list: number): void {
        if (this.device !== null) {
            this.device.glCallList(list);
        } else {
            this.record(`glCallList(${list})`);
        }
    }

    // 647 jaggl/OpenGL.glColor4ub(BBBB)V / OpenGL.glColor4ub
    glColor4ub(red: number, green: number, blue: number, alpha: number): void {
        const scale = OpenGLContext.unsignedByteScale;
        if (this.device !== null) {
            this.device.glColor4f(Math.fround((red & 255) * scale), Math.fround((green & 255) * scale), Math.fround((blue & 255) * scale), Math.fround((alpha & 255) * scale));
        } else {
            this.record(`glColor4ub(${red & 255},${green & 255},${blue & 255},${alpha & 255})`);
        }
    }

    // 647 jaggl/OpenGL.glDeleteBuffersARB(I[II)V / OpenGL.glDeleteBuffersARB
    glDeleteBuffersARB(n: number, ids: Int32Array | null, idsOffset: number): void {
        if (this.device !== null) {
            this.device.glDeleteBuffersARB(n, ids, idsOffset);
        } else {
            this.record(`glDeleteBuffersARB(${n})`);
        }
    }

    // 647 jaggl/OpenGL.glDeleteLists(II)V / OpenGL.glDeleteLists
    glDeleteLists(list: number, range: number): void {
        if (this.device !== null) {
            this.device.glDeleteLists(list, range);
        } else {
            this.record(`glDeleteLists(${list},${range})`);
        }
    }

    // 647 jaggl/OpenGL.glDeleteTextures(I[II)V / OpenGL.glDeleteTextures
    glDeleteTextures(n: number, textures: Int32Array | null, texturesOffset: number): void {
        if (this.device !== null && this.getExt().glDeleteTextures !== undefined) {
            requireNonNull(this.getExt().glDeleteTextures).call(this.device, n, textures, texturesOffset);
        } else if (this.device !== null) {
            this.device.glDeleteTextures(n, textures, texturesOffset);
        } else {
            this.record(`glDeleteTextures(${n})`);
        }
    }

    // 647 jaggl/OpenGL.glDisable(I)V / OpenGL.glDisable
    glDisable(cap: number): void {
        if (this.device !== null) {
            this.device.glDisable(cap);
        } else {
            this.record(`glDisable(${cap})`);
        }
    }

    // 647 jaggl/OpenGL.glEnable(I)V / OpenGL.glEnable
    glEnable(cap: number): void {
        if (this.device !== null) {
            this.device.glEnable(cap);
        } else {
            this.record(`glEnable(${cap})`);
        }
    }

    // 647 jaggl/OpenGL.glEnd()V / OpenGL.glEnd
    glEnd(): void {
        if (this.device !== null) {
            this.device.glEnd();
        } else {
            this.record('glEnd()');
        }
    }

    // 647 jaggl/OpenGL.glEndList()V / OpenGL.glEndList
    glEndList(): void {
        if (this.device !== null) {
            this.device.glEndList();
        } else {
            this.record('glEndList()');
        }
    }

    // 647 jaggl/OpenGL.glGenBuffersARB(I[II)V / OpenGL.glGenBuffersARB
    glGenBuffersARB(n: number, ids: Int32Array | null, idsOffset: number): void {
        if (this.device !== null) {
            this.device.glGenBuffersARB(n, ids, idsOffset);
            return;
        }
        if (ids !== null) {
            for (let i = 0; i < n; i++) {
                arrayPutI32(ids, (idsOffset + i) | 0, this.nextBufferId++);
            }
        }
        this.record(`glGenBuffersARB(${n})`);
    }

    // 647 jaggl/OpenGL.glGenLists(I)I / OpenGL.glGenLists
    glGenLists(range: number): number {
        if (this.device !== null) {
            return this.device.glGenLists(range);
        }
        const first = this.nextListId;
        this.nextListId = (this.nextListId + range) | 0;
        this.record(`glGenLists(${range})->${first}`);
        return first;
    }

    // 647 jaggl/OpenGL.glGenTextures(I[II)V / OpenGL.glGenTextures
    glGenTextures(n: number, textures: Int32Array | null, texturesOffset: number): void {
        if (this.device !== null) {
            this.device.glGenTextures(n, textures, texturesOffset);
            return;
        }
        if (textures !== null) {
            for (let i = 0; i < n; i++) {
                arrayPutI32(textures, (texturesOffset + i) | 0, this.nextTextureId++);
            }
        }
        this.record(`glGenTextures(${n})`);
    }

    // 647 jaggl/OpenGL.glGetIntegerv(I[II)V / OpenGL.glGetIntegerv
    glGetIntegerv(pname: number, params: Int32Array | null, paramsOffset: number): void {
        if (pname === 34018 && this.maxTextureUnitsOverride !== null && params !== null) {
            arrayPutI32(params, paramsOffset, this.maxTextureUnitsOverride);
            return;
        }
        if (this.device !== null) {
            this.device.glGetIntegerv(pname, params, paramsOffset);
            return;
        }
        if (params !== null) {
            if (pname === 34018) {
                arrayPutI32(params, paramsOffset, 8);
            } else if (pname === 34379) {
                arrayPutI32(params, paramsOffset, -1);
            }
        }
    }

    // 647 jaggl/OpenGL.glLoadIdentity()V / OpenGL.glLoadIdentity
    glLoadIdentity(): void {
        if (this.device !== null) {
            this.device.glLoadIdentity();
        } else {
            this.record('glLoadIdentity()');
        }
    }

    // 647 jaggl/OpenGL.glLoadMatrixf([FI)V / OpenGL.glLoadMatrixf
    glLoadMatrixf(m: Float32Array | null, mOffset: number): void {
        if (this.device !== null) {
            this.device.glLoadMatrixf(m, mOffset);
        } else {
            this.record(`glLoadMatrixf(${mOffset})`);
        }
    }

    // 647 jaggl/OpenGL.glMatrixMode(I)V / OpenGL.glMatrixMode
    glMatrixMode(mode: number): void {
        if (this.device !== null) {
            this.device.glMatrixMode(mode);
        } else {
            this.record(`glMatrixMode(${mode})`);
        }
    }

    // 647 jaggl/OpenGL.glMultiTexCoord2f(IFF)V / OpenGL.glMultiTexCoord2f
    glMultiTexCoord2f(target: number, s: number, t: number): void {
        if (this.device !== null) {
            this.device.glMultiTexCoord2f(target, s, t);
        } else {
            this.record(`glMultiTexCoord2f(${target})`);
        }
    }

    // 647 jaggl/OpenGL.glNewList(II)V / OpenGL.glNewList
    glNewList(list: number, mode: number): void {
        if (this.device !== null) {
            this.device.glNewList(list, mode);
        } else {
            this.record(`glNewList(${list},${mode})`);
        }
    }

    // 647 jaggl/OpenGL.glPixelStorei(II)V / OpenGL.glPixelStorei
    glPixelStorei(pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glPixelStorei(pname, param);
        } else {
            this.record(`glPixelStorei(${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glPopMatrix()V / OpenGL.glPopMatrix
    glPopMatrix(): void {
        if (this.device !== null) {
            this.device.glPopMatrix();
        } else {
            this.record('glPopMatrix()');
        }
    }

    // 647 jaggl/OpenGL.glProgramLocalParameter4fARB(IIFFFF)V / OpenGL.glProgramLocalParameter4fARB
    glProgramLocalParameter4fARB(target: number, index: number, x: number, y: number, z: number, w: number): void {
        if (this.device !== null) {
            this.device.glProgramLocalParameter4fARB(target, index, x, y, z, w);
        } else {
            this.record(`glProgramLocalParameter4fARB(${target},${index})`);
        }
    }

    // 647 jaggl/OpenGL.glProgramLocalParameter4fvARB(II[FI)V / OpenGL.glProgramLocalParameter4fvARB
    glProgramLocalParameter4fvARB(target: number, index: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glProgramLocalParameter4fvARB(target, index, params, paramsOffset);
        } else {
            this.record(`glProgramLocalParameter4fvARB(${target},${index})`);
        }
    }

    // 647 jaggl/OpenGL.glPushMatrix()V / OpenGL.glPushMatrix
    glPushMatrix(): void {
        if (this.device !== null) {
            this.device.glPushMatrix();
        } else {
            this.record('glPushMatrix()');
        }
    }

    // 647 jaggl/OpenGL.glRotatef(FFFF)V / OpenGL.glRotatef
    glRotatef(angle: number, x: number, y: number, z: number): void {
        if (this.device !== null) {
            this.device.glRotatef(angle, x, y, z);
        } else {
            this.record(`glRotatef(${angle})`);
        }
    }

    // 647 jaggl/OpenGL.glScalef(FFF)V / OpenGL.glScalef
    glScalef(x: number, y: number, z: number): void {
        if (this.device !== null) {
            this.device.glScalef(x, y, z);
        } else {
            this.record(`glScalef(${x},${y},${z})`);
        }
    }

    // 647 jaggl/OpenGL.glTexCoord2f(FF)V / OpenGL.glTexCoord2f
    glTexCoord2f(s: number, t: number): void {
        if (this.device !== null) {
            this.device.glTexCoord2f(s, t);
        }
    }

    // 647 jaggl/OpenGL.glTexEnvf(IIF)V / OpenGL.glTexEnvf
    glTexEnvf(target: number, pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glTexEnvf(target, pname, param);
        } else {
            this.record(`glTexEnvf(${target},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glTexGenfv(II[FI)V / OpenGL.glTexGenfv
    glTexGenfv(coord: number, pname: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glTexGenfv(coord, pname, params, paramsOffset);
        } else {
            this.record(`glTexGenfv(${coord},${pname})`);
        }
    }

    // 647 jaggl/OpenGL.glTexGeni(III)V / OpenGL.glTexGeni
    glTexGeni(coord: number, pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glTexGeni(coord, pname, param);
        } else {
            this.record(`glTexGeni(${coord},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glTexParameteri(III)V / OpenGL.glTexParameteri
    glTexParameteri(target: number, pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glTexParameteri(target, pname, param);
        } else {
            this.record(`glTexParameteri(${target},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glTexParameterf(IIF)V / OpenGL.glTexParameterf
    glTexParameterf(target: number, pname: number, param: number): void {
        if (this.device !== null && this.getExt().glTexParameterf !== undefined) {
            requireNonNull(this.getExt().glTexParameterf).call(this.device, target, pname, param);
        } else {
            this.record(`glTexParameterf(${target},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glTranslatef(FFF)V / OpenGL.glTranslatef
    glTranslatef(x: number, y: number, z: number): void {
        if (this.device !== null) {
            this.device.glTranslatef(x, y, z);
        } else {
            this.record(`glTranslatef(${x},${y},${z})`);
        }
    }

    // 647 jaggl/OpenGL.glVertex2f(FF)V / OpenGL.glVertex2f
    glVertex2f(x: number, y: number): void {
        if (this.device !== null) {
            this.device.glVertex2f(x, y);
        }
    }

    // 647 jaggl/OpenGL.glVertex2i(II)V / OpenGL.glVertex2i
    glVertex2i(x: number, y: number): void {
        if (this.device !== null) {
            const ext = this.getExt();
            if (ext.glVertex2i !== undefined) {
                ext.glVertex2i(x, y);
            } else {
                this.device.glVertex2f(x, y);
            }
        }
    }

    // 647 jaggl/OpenGL.glVertex3f(FFF)V / OpenGL.glVertex3f
    glVertex3f(x: number, y: number, z: number): void {
        if (this.device !== null) {
            const ext = this.getExt();
            if (ext.glVertex3f !== undefined) {
                ext.glVertex3f(x, y, z);
            }
        }
    }

    // 647 jaggl/OpenGL.glActiveTexture(I)V / OpenGL.glActiveTexture
    glActiveTexture(texture: number): void {
        if (this.device !== null) {
            this.device.glActiveTexture(texture);
        } else {
            this.record(`glActiveTexture(${texture})`);
        }
    }

    // 647 jaggl/OpenGL.glClientActiveTexture(I)V / OpenGL.glClientActiveTexture
    glClientActiveTexture(texture: number): void {
        if (this.device !== null) {
            this.device.glClientActiveTexture(texture);
        } else {
            this.record(`glClientActiveTexture(${texture})`);
        }
    }

    // 647 jaggl/OpenGL.glEnableClientState(I)V / OpenGL.glEnableClientState
    glEnableClientState(array: number): void {
        if (this.device !== null) {
            this.device.glEnableClientState(array);
        } else {
            this.record(`glEnableClientState(${array})`);
        }
    }

    // 647 jaggl/OpenGL.glDisableClientState(I)V / OpenGL.glDisableClientState
    glDisableClientState(array: number): void {
        if (this.device !== null) {
            this.device.glDisableClientState(array);
        } else {
            this.record(`glDisableClientState(${array})`);
        }
    }

    // 647 jaggl/OpenGL.glVertexPointer(IIIJ)V / OpenGL.glVertexPointer
    glVertexPointer(size: number, type: number, stride: number, pointer: bigint): void {
        if (this.device !== null) {
            this.device.glVertexPointer(size, type, stride, pointer);
        } else {
            this.record(`glVertexPointer(${size},${type},${stride},${pointer})`);
        }
    }

    // 647 jaggl/OpenGL.glNormalPointer(IIJ)V / OpenGL.glNormalPointer
    glNormalPointer(type: number, stride: number, pointer: bigint): void {
        if (this.device !== null) {
            this.device.glNormalPointer(type, stride, pointer);
        } else {
            this.record(`glNormalPointer(${type},${stride},${pointer})`);
        }
    }

    // 647 jaggl/OpenGL.glColorPointer(IIIJ)V / OpenGL.glColorPointer
    glColorPointer(size: number, type: number, stride: number, pointer: bigint): void {
        if (this.device !== null) {
            this.device.glColorPointer(size, type, stride, pointer);
        } else {
            this.record(`glColorPointer(${size},${type},${stride},${pointer})`);
        }
    }

    // 647 jaggl/OpenGL.glTexCoordPointer(IIIJ)V / OpenGL.glTexCoordPointer
    glTexCoordPointer(size: number, type: number, stride: number, pointer: bigint): void {
        if (this.device !== null) {
            this.device.glTexCoordPointer(size, type, stride, pointer);
        } else {
            this.record(`glTexCoordPointer(${size},${type},${stride},${pointer})`);
        }
    }

    // 647 jaggl/OpenGL.glBlendFunc(II)V / OpenGL.glBlendFunc
    glBlendFunc(sfactor: number, dfactor: number): void {
        if (this.device !== null) {
            this.device.glBlendFunc(sfactor, dfactor);
        } else {
            this.record(`glBlendFunc(${sfactor},${dfactor})`);
        }
    }

    // 647 jaggl/OpenGL.glClear(I)V / OpenGL.glClear
    glClear(mask: number): void {
        if (this.device !== null) {
            this.device.glClear(mask);
        } else {
            this.record(`glClear(${mask})`);
        }
    }

    // 647 jaggl/OpenGL.glClearColor(FFFF)V / OpenGL.glClearColor
    glClearColor(red: number, green: number, blue: number, alpha: number): void {
        if (this.device !== null) {
            this.device.glClearColor(red, green, blue, alpha);
        } else {
            this.record(`glClearColor(${red},${green},${blue},${alpha})`);
        }
    }

    // 647 jaggl/OpenGL.glClearDepth(F)V / OpenGL.glClearDepth
    glClearDepth(depth: number): void {
        if (this.device !== null && this.getExt().glClearDepth !== undefined) {
            requireNonNull(this.getExt().glClearDepth).call(this.device, depth);
        } else {
            this.record(`glClearDepth(${depth})`);
        }
    }

    // 647 jaggl/OpenGL.glColorMask(ZZZZ)V / OpenGL.glColorMask
    glColorMask(red: boolean, green: boolean, blue: boolean, alpha: boolean): void {
        if (this.device !== null) {
            this.device.glColorMask(red, green, blue, alpha);
        } else {
            this.record(`glColorMask(${red},${green},${blue},${alpha})`);
        }
    }

    // 647 jaggl/OpenGL.glDepthMask(Z)V / OpenGL.glDepthMask
    glDepthMask(flag: boolean): void {
        if (this.device !== null) {
            this.device.glDepthMask(flag);
        } else {
            this.record(`glDepthMask(${flag})`);
        }
    }

    // 647 jaggl/OpenGL.glDepthFunc(I)V / OpenGL.glDepthFunc
    glDepthFunc(func: number): void {
        if (this.device !== null) {
            this.device.glDepthFunc(func);
        } else {
            this.record(`glDepthFunc(${func})`);
        }
    }

    // 647 jaggl/OpenGL.glAlphaFunc(IF)V / OpenGL.glAlphaFunc
    glAlphaFunc(func: number, ref: number): void {
        if (this.device !== null) {
            this.device.glAlphaFunc(func, ref);
        } else {
            this.record(`glAlphaFunc(${func},${ref})`);
        }
    }

    // 647 jaggl/OpenGL.glCullFace(I)V / OpenGL.glCullFace
    glCullFace(mode: number): void {
        if (this.device !== null) {
            this.device.glCullFace(mode);
        } else {
            this.record(`glCullFace(${mode})`);
        }
    }

    // 647 jaggl/OpenGL.glShadeModel(I)V / OpenGL.glShadeModel
    glShadeModel(mode: number): void {
        if (this.device !== null) {
            this.device.glShadeModel(mode);
        } else {
            this.record(`glShadeModel(${mode})`);
        }
    }

    // 647 jaggl/OpenGL.glFogi(II)V / OpenGL.glFogi
    glFogi(pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glFogi(pname, param);
        } else {
            this.record(`glFogi(${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glFogf(IF)V / OpenGL.glFogf
    glFogf(pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glFogf(pname, param);
        } else {
            this.record(`glFogf(${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glFogfv(I[FI)V / OpenGL.glFogfv
    glFogfv(pname: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glFogfv(pname, params, paramsOffset);
        } else {
            this.record(`glFogfv(${pname})`);
        }
    }

    // 647 jaggl/OpenGL.glLightModelfv(I[FI)V / OpenGL.glLightModelfv
    glLightModelfv(pname: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glLightModelfv(pname, params, paramsOffset);
        } else {
            this.record(`glLightModelfv(${pname})`);
        }
    }

    // 647 jaggl/OpenGL.glLightf(IIF)V / OpenGL.glLightf
    glLightf(light: number, pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glLightf(light, pname, param);
        } else {
            this.record(`glLightf(${light},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glLightfv(II[FI)V / OpenGL.glLightfv
    glLightfv(light: number, pname: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glLightfv(light, pname, params, paramsOffset);
        } else {
            this.record(`glLightfv(${light},${pname})`);
        }
    }

    // 647 jaggl/OpenGL.glMultMatrixf([FI)V / OpenGL.glMultMatrixf
    glMultMatrixf(m: Float32Array | null, mOffset: number): void {
        if (this.device !== null) {
            this.device.glMultMatrixf(m, mOffset);
        } else {
            this.record(`glMultMatrixf(${mOffset})`);
        }
    }

    // 647 jaggl/OpenGL.glOrtho(DDDDDD)V / OpenGL.glOrtho
    glOrtho(left: number, right: number, bottom: number, top: number, zNear: number, zFar: number): void {
        if (this.device !== null) {
            this.device.glOrtho(left, right, bottom, top, zNear, zFar);
        } else {
            this.record(`glOrtho(${left},${right},${bottom},${top},${zNear},${zFar})`);
        }
    }

    // 647 jaggl/OpenGL.glFrustum(DDDDDD)V / OpenGL.glFrustum
    glFrustum(left: number, right: number, bottom: number, top: number, zNear: number, zFar: number): void {
        if (this.device !== null && this.getExt().glFrustum !== undefined) {
            requireNonNull(this.getExt().glFrustum).call(this.device, left, right, bottom, top, zNear, zFar);
        } else {
            this.record(`glFrustum(${left},${right},${bottom},${top},${zNear},${zFar})`);
        }
    }

    // 647 jaggl/OpenGL.glScissor(IIII)V / OpenGL.glScissor
    glScissor(x: number, y: number, width: number, height: number): void {
        if (this.device !== null) {
            this.device.glScissor(x, y, width, height);
        } else {
            this.record(`glScissor(${x},${y},${width},${height})`);
        }
    }

    // 647 jaggl/OpenGL.glTexEnvfv(II[FI)V / OpenGL.glTexEnvfv
    glTexEnvfv(target: number, pname: number, params: Float32Array | null, paramsOffset: number): void {
        if (this.device !== null) {
            this.device.glTexEnvfv(target, pname, params, paramsOffset);
        } else {
            this.record(`glTexEnvfv(${target},${pname})`);
        }
    }

    // 647 jaggl/OpenGL.glTexEnvi(III)V / OpenGL.glTexEnvi
    glTexEnvi(target: number, pname: number, param: number): void {
        if (this.device !== null) {
            this.device.glTexEnvi(target, pname, param);
        } else {
            this.record(`glTexEnvi(${target},${pname},${param})`);
        }
    }

    // 647 jaggl/OpenGL.glViewport(IIII)V / OpenGL.glViewport
    glViewport(x: number, y: number, width: number, height: number): void {
        if (this.device !== null) {
            this.device.glViewport(x, y, width, height);
        } else {
            this.record(`glViewport(${x},${y},${width},${height})`);
        }
    }

    // 647 jaggl/OpenGL.glGenFramebuffersEXT(I[II)V / OpenGL.glGenFramebuffersEXT
    glGenFramebuffersEXT(n: number, ids: Int32Array, offset: number): void {
        if (this.device !== null && this.getExt().glGenFramebuffersEXT !== undefined) {
            requireNonNull(this.getExt().glGenFramebuffersEXT).call(this.device, n, ids, offset);
            return;
        }
        for (let i: number = 0; i < n; i++) {
            arrayPutI32(ids, (offset + i) | 0, this.nextFboId++);
        }
    }

    // 647 jaggl/OpenGL.glDeleteFramebuffersEXT(I[II)V / OpenGL.glDeleteFramebuffersEXT
    glDeleteFramebuffersEXT(n: number, ids: Int32Array, offset: number): void {
        this.record(`glDeleteFramebuffersEXT(${n})`);
        if (this.device !== null && this.getExt().glDeleteFramebuffersEXT !== undefined) {
            requireNonNull(this.getExt().glDeleteFramebuffersEXT).call(this.device, n, ids, offset);
        }
    }

    // 647 jaggl/OpenGL.glBindFramebufferEXT(II)V / OpenGL.glBindFramebufferEXT
    glBindFramebufferEXT(target: number, framebuffer: number): void {
        if (this.device !== null && this.getExt().glBindFramebufferEXT !== undefined) {
            requireNonNull(this.getExt().glBindFramebufferEXT).call(this.device, target, framebuffer);
        }
    }

    // 647 jaggl/OpenGL.glFramebufferTexture2DEXT(IIIII)V / OpenGL.glFramebufferTexture2DEXT
    glFramebufferTexture2DEXT(target: number, attachment: number, textarget: number, texture: number, level: number): void {
        if (this.device !== null && this.getExt().glFramebufferTexture2DEXT !== undefined) {
            requireNonNull(this.getExt().glFramebufferTexture2DEXT).call(this.device, target, attachment, textarget, texture, level);
        }
    }

    // 647 jaggl/OpenGL.glFramebufferTexture3DEXT(IIIIII)V / OpenGL.glFramebufferTexture3DEXT
    glFramebufferTexture3DEXT(target: number, attachment: number, textarget: number, texture: number, level: number, zoffset: number): void {
        if (this.device !== null && this.getExt().glFramebufferTexture3DEXT !== undefined) {
            requireNonNull(this.getExt().glFramebufferTexture3DEXT).call(this.device, target, attachment, textarget, texture, level, zoffset);
        }
    }

    // 647 jaggl/OpenGL.glFramebufferRenderbufferEXT(IIII)V / OpenGL.glFramebufferRenderbufferEXT
    glFramebufferRenderbufferEXT(target: number, attachment: number, renderbuffertarget: number, renderbuffer: number): void {
        if (this.device !== null && this.getExt().glFramebufferRenderbufferEXT !== undefined) {
            requireNonNull(this.getExt().glFramebufferRenderbufferEXT).call(this.device, target, attachment, renderbuffertarget, renderbuffer);
        }
    }

    // 647 jaggl/OpenGL.glCheckFramebufferStatusEXT(I)I / OpenGL.glCheckFramebufferStatusEXT
    glCheckFramebufferStatusEXT(target: number): number {
        if (this.device !== null && this.getExt().glCheckFramebufferStatusEXT !== undefined) {
            return requireNonNull(this.getExt().glCheckFramebufferStatusEXT).call(this.device, target);
        }
        return 36053;
    }

    // 647 jaggl/OpenGL.glBlitFramebufferEXT(IIIIIIIIII)V / OpenGL.glBlitFramebufferEXT
    glBlitFramebufferEXT(srcX0: number, srcY0: number, srcX1: number, srcY1: number, dstX0: number, dstY0: number, dstX1: number, dstY1: number, mask: number, filter: number): void {
        if (this.device !== null && this.getExt().glBlitFramebufferEXT !== undefined) {
            requireNonNull(this.getExt().glBlitFramebufferEXT).call(this.device, srcX0, srcY0, srcX1, srcY1, dstX0, dstY0, dstX1, dstY1, mask, filter);
        }
    }

    // 647 jaggl/OpenGL.glCopyTexImage2D(IIIIIIII)V / OpenGL.glCopyTexImage2D
    glCopyTexImage2D(target: number, level: number, internalFormat: number, x: number, y: number, width: number, height: number, border: number): void {
        if (this.device !== null && this.getExt().glCopyTexImage2D !== undefined) {
            requireNonNull(this.getExt().glCopyTexImage2D).call(this.device, target, level, internalFormat, x, y, width, height, border);
        }
    }

    // 647 jaggl/OpenGL.glCopyTexSubImage2D(IIIIIIII)V / OpenGL.glCopyTexSubImage2D
    glCopyTexSubImage2D(target: number, level: number, xoffset: number, yoffset: number, x: number, y: number, width: number, height: number): void {
        if (this.device !== null && this.getExt().glCopyTexSubImage2D !== undefined) {
            requireNonNull(this.getExt().glCopyTexSubImage2D).call(this.device, target, level, xoffset, yoffset, x, y, width, height);
        }
    }

    // 647 jaggl/OpenGL.glCopyTexSubImage3D(IIIIIIIII)V / OpenGL.glCopyTexSubImage3D
    glCopyTexSubImage3D(target: number, level: number, xoffset: number, yoffset: number, zoffset: number, x: number, y: number, width: number, height: number): void {
        if (this.device !== null && this.getExt().glCopyTexSubImage3D !== undefined) {
            requireNonNull(this.getExt().glCopyTexSubImage3D).call(this.device, target, level, xoffset, yoffset, zoffset, x, y, width, height);
        }
    }

    // 647 jaggl/OpenGL.glGenerateMipmapEXT(I)V / OpenGL.glGenerateMipmapEXT
    glGenerateMipmapEXT(target: number): void {
        if (this.device !== null && this.getExt().glGenerateMipmapEXT !== undefined) {
            requireNonNull(this.getExt().glGenerateMipmapEXT).call(this.device, target);
        }
    }

    // 647 jaggl/OpenGL.glGenRenderbuffersEXT(I[II)V / OpenGL.glGenRenderbuffersEXT
    glGenRenderbuffersEXT(n: number, ids: Int32Array, offset: number): void {
        if (this.device !== null && this.getExt().glGenRenderbuffersEXT !== undefined) {
            requireNonNull(this.getExt().glGenRenderbuffersEXT).call(this.device, n, ids, offset);
            return;
        }
        for (let i: number = 0; i < n; i++) {
            arrayPutI32(ids, (offset + i) | 0, this.nextRboId++);
        }
    }

    // 647 jaggl/OpenGL.glDeleteRenderbuffersEXT(I[II)V / OpenGL.glDeleteRenderbuffersEXT
    glDeleteRenderbuffersEXT(n: number, ids: Int32Array, offset: number): void {
        this.record(`glDeleteRenderbuffersEXT(${n})`);
        if (this.device !== null && this.getExt().glDeleteRenderbuffersEXT !== undefined) {
            requireNonNull(this.getExt().glDeleteRenderbuffersEXT).call(this.device, n, ids, offset);
        }
    }

    // 647 jaggl/OpenGL.glBindRenderbufferEXT(II)V / OpenGL.glBindRenderbufferEXT
    glBindRenderbufferEXT(target: number, renderbuffer: number): void {
        if (this.device !== null && this.getExt().glBindRenderbufferEXT !== undefined) {
            requireNonNull(this.getExt().glBindRenderbufferEXT).call(this.device, target, renderbuffer);
        }
    }

    // 647 jaggl/OpenGL.glRenderbufferStorageEXT(IIII)V / OpenGL.glRenderbufferStorageEXT
    glRenderbufferStorageEXT(target: number, internalFormat: number, width: number, height: number): void {
        if (this.device !== null && this.getExt().glRenderbufferStorageEXT !== undefined) {
            requireNonNull(this.getExt().glRenderbufferStorageEXT).call(this.device, target, internalFormat, width, height);
        }
    }

    // 647 jaggl/OpenGL.glRenderbufferStorageMultisampleEXT(IIIII)V / OpenGL.glRenderbufferStorageMultisampleEXT
    glRenderbufferStorageMultisampleEXT(target: number, samples: number, internalFormat: number, width: number, height: number): void {
        if (this.device !== null && this.getExt().glRenderbufferStorageMultisampleEXT !== undefined) {
            requireNonNull(this.getExt().glRenderbufferStorageMultisampleEXT).call(this.device, target, samples, internalFormat, width, height);
        }
    }

    // 647 jaggl/OpenGL.glCreateShaderObjectARB(I)J / OpenGL.glCreateShaderObjectARB
    glCreateShaderObjectARB(shaderType: number): bigint {
        if (this.device !== null && this.getExt().glCreateShaderObjectARB !== undefined) {
            return requireNonNull(this.getExt().glCreateShaderObjectARB).call(this.device, shaderType);
        }
        return this.nextShaderHandle++;
    }

    // 647 jaggl/OpenGL.glShaderSourceARB(JLjava/lang/String;)V / OpenGL.glShaderSourceARB
    glShaderSourceARB(shader: bigint, source: string): void {
        if (this.device !== null && this.getExt().glShaderSourceARB !== undefined) {
            requireNonNull(this.getExt().glShaderSourceARB).call(this.device, shader, source);
        }
    }

    // 647 jaggl/OpenGL.glShaderSourceRawARB(J[B)V / OpenGL.glShaderSourceRawARB
    glShaderSourceRawARB(shader: bigint, source: Uint8Array | Int8Array): void {
        if (this.device !== null && this.getExt().glShaderSourceRawARB !== undefined) {
            requireNonNull(this.getExt().glShaderSourceRawARB).call(this.device, shader, source);
        }
    }

    // 647 jaggl/OpenGL.glCompileShaderARB(J)V / OpenGL.glCompileShaderARB
    glCompileShaderARB(shader: bigint): void {
        if (this.device !== null && this.getExt().glCompileShaderARB !== undefined) {
            requireNonNull(this.getExt().glCompileShaderARB).call(this.device, shader);
        }
    }

    // 647 jaggl/OpenGL.glCreateProgramObjectARB()J / OpenGL.glCreateProgramObjectARB
    glCreateProgramObjectARB(): bigint {
        if (this.device !== null && this.getExt().glCreateProgramObjectARB !== undefined) {
            return requireNonNull(this.getExt().glCreateProgramObjectARB).call(this.device);
        }
        return this.nextShaderHandle++;
    }

    // 647 jaggl/OpenGL.glAttachObjectARB(JJ)V / OpenGL.glAttachObjectARB
    glAttachObjectARB(program: bigint, shader: bigint): void {
        if (this.device !== null && this.getExt().glAttachObjectARB !== undefined) {
            requireNonNull(this.getExt().glAttachObjectARB).call(this.device, program, shader);
        }
    }

    // 647 jaggl/OpenGL.glDetachObjectARB(JJ)V / OpenGL.glDetachObjectARB
    glDetachObjectARB(program: bigint, shader: bigint): void {
        if (this.device !== null && this.getExt().glDetachObjectARB !== undefined) {
            requireNonNull(this.getExt().glDetachObjectARB).call(this.device, program, shader);
        }
    }

    // 647 jaggl/OpenGL.glLinkProgramARB(J)V / OpenGL.glLinkProgramARB
    glLinkProgramARB(program: bigint): void {
        if (this.device !== null && this.getExt().glLinkProgramARB !== undefined) {
            requireNonNull(this.getExt().glLinkProgramARB).call(this.device, program);
        }
    }

    // 647 jaggl/OpenGL.glUseProgramObjectARB(J)V / OpenGL.glUseProgramObjectARB
    glUseProgramObjectARB(program: bigint): void {
        this.record(`glUseProgramObjectARB(${program})`);
        if (this.device !== null && this.getExt().glUseProgramObjectARB !== undefined) {
            requireNonNull(this.getExt().glUseProgramObjectARB).call(this.device, program);
        }
    }

    // 647 jaggl/OpenGL.glDeleteObjectARB(J)V / OpenGL.glDeleteObjectARB
    glDeleteObjectARB(obj: bigint): void {
        this.record(`glDeleteObjectARB(${obj})`);
        if (this.device !== null && this.getExt().glDeleteObjectARB !== undefined) {
            requireNonNull(this.getExt().glDeleteObjectARB).call(this.device, obj);
        }
    }

    // 647 jaggl/OpenGL.glGetObjectParameterivARB(JI[II)V / OpenGL.glGetObjectParameterivARB
    glGetObjectParameterivARB(obj: bigint, pname: number, params: Int32Array, offset: number): void {
        if (this.device !== null && this.getExt().glGetObjectParameterivARB !== undefined) {
            requireNonNull(this.getExt().glGetObjectParameterivARB).call(this.device, obj, pname, params, offset);
            return;
        }
        arrayPutI32(params, offset, 1);
    }

    // 647 jaggl/OpenGL.glGetInfoLogARB(JI[II[BI)V / OpenGL.glGetInfoLogARB
    glGetInfoLogARB(obj: bigint, maxLength: number, length: Int32Array, lengthOffset: number, infoLog: Uint8Array | Int8Array, infoLogOffset: number): void {
        if (this.device !== null && this.getExt().glGetInfoLogARB !== undefined) {
            requireNonNull(this.getExt().glGetInfoLogARB).call(this.device, obj, maxLength, length, lengthOffset, infoLog, infoLogOffset);
            return;
        }
        arrayPutI32(length, lengthOffset, 0);
    }

    // 647 jaggl/OpenGL.glGetUniformLocationARB(JLjava/lang/String;)I / OpenGL.glGetUniformLocationARB
    glGetUniformLocationARB(program: bigint, name: string): number {
        if (this.device !== null && this.getExt().glGetUniformLocationARB !== undefined) {
            return requireNonNull(this.getExt().glGetUniformLocationARB).call(this.device, program, name);
        }
        return 0;
    }

    // 647 jaggl/OpenGL.glUniform1iARB(II)V / OpenGL.glUniform1iARB
    glUniform1iARB(location: number, v0: number): void {
        if (this.device !== null && this.getExt().glUniform1iARB !== undefined) {
            requireNonNull(this.getExt().glUniform1iARB).call(this.device, location, v0);
        }
    }

    // 647 jaggl/OpenGL.glUniform1fARB(IF)V / OpenGL.glUniform1fARB
    glUniform1fARB(location: number, v0: number): void {
        if (this.device !== null && this.getExt().glUniform1fARB !== undefined) {
            requireNonNull(this.getExt().glUniform1fARB).call(this.device, location, v0);
        }
    }

    // 647 jaggl/OpenGL.glUniform2fARB(IFF)V / OpenGL.glUniform2fARB
    glUniform2fARB(location: number, v0: number, v1: number): void {
        if (this.device !== null && this.getExt().glUniform2fARB !== undefined) {
            requireNonNull(this.getExt().glUniform2fARB).call(this.device, location, v0, v1);
        }
    }

    // 647 jaggl/OpenGL.glUniform3fARB(IFFF)V / OpenGL.glUniform3fARB
    glUniform3fARB(location: number, v0: number, v1: number, v2: number): void {
        if (this.device !== null && this.getExt().glUniform3fARB !== undefined) {
            requireNonNull(this.getExt().glUniform3fARB).call(this.device, location, v0, v1, v2);
        }
    }

    // 647 jaggl/OpenGL.glUniform4fARB(IFFFF)V / OpenGL.glUniform4fARB
    glUniform4fARB(location: number, v0: number, v1: number, v2: number, v3: number): void {
        if (this.device !== null && this.getExt().glUniform4fARB !== undefined) {
            requireNonNull(this.getExt().glUniform4fARB).call(this.device, location, v0, v1, v2, v3);
        }
    }

    // 647 jaggl/OpenGL.glUniformMatrix2fvARB(IIZ[FI)V / OpenGL.glUniformMatrix2fvARB
    glUniformMatrix2fvARB(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void {
        if (this.device !== null && this.getExt().glUniformMatrix2fvARB !== undefined) {
            requireNonNull(this.getExt().glUniformMatrix2fvARB).call(this.device, location, count, transpose, value, offset);
        }
    }

    // 647 jaggl/OpenGL.glUniformMatrix3fvARB(IIZ[FI)V / OpenGL.glUniformMatrix3fvARB
    glUniformMatrix3fvARB(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void {
        if (this.device !== null && this.getExt().glUniformMatrix3fvARB !== undefined) {
            requireNonNull(this.getExt().glUniformMatrix3fvARB).call(this.device, location, count, transpose, value, offset);
        }
    }

    // 647 jaggl/OpenGL.glUniformMatrix4fvARB(IIZ[FI)V / OpenGL.glUniformMatrix4fvARB
    glUniformMatrix4fvARB(location: number, count: number, transpose: boolean, value: Float32Array, offset: number): void {
        if (this.device !== null && this.getExt().glUniformMatrix4fvARB !== undefined) {
            requireNonNull(this.getExt().glUniformMatrix4fvARB).call(this.device, location, count, transpose, value, offset);
        }
    }

    // 647 jaggl/OpenGL.glDrawBuffer(I)V / OpenGL.glDrawBuffer
    glDrawBuffer(mode: number): void {
        this.record(`glDrawBuffer(${mode})`);
        if (this.device !== null && this.getExt().glDrawBuffer !== undefined) {
            requireNonNull(this.getExt().glDrawBuffer).call(this.device, mode);
        }
    }

    // 647 jaggl/OpenGL.glDrawBuffersARB(I[II)V / OpenGL.glDrawBuffersARB
    glDrawBuffersARB(n: number, bufs: Int32Array, offset: number): void {
        if (this.device !== null && this.getExt().glDrawBuffersARB !== undefined) {
            requireNonNull(this.getExt().glDrawBuffersARB).call(this.device, n, bufs, offset);
        }
    }

    // 647 jaggl/OpenGL.glReadBuffer(I)V / OpenGL.glReadBuffer
    glReadBuffer(mode: number): void {
        this.record(`glReadBuffer(${mode})`);
        if (this.device !== null && this.getExt().glReadBuffer !== undefined) {
            requireNonNull(this.getExt().glReadBuffer).call(this.device, mode);
        }
    }

    // 647 jaggl/OpenGL.glReadPixelsi(IIIIII[II)V / OpenGL.glReadPixelsi
    glReadPixelsi(x: number, y: number, width: number, height: number, format: number, type: number, pixels: Int32Array, offset: number): void {
        this.record(`glReadPixelsi(${x},${y},${width},${height},${format},${type},${offset})`);
        if (this.device !== null && this.getExt().glReadPixelsi !== undefined) {
            requireNonNull(this.getExt().glReadPixelsi).call(this.device, x, y, width, height, format, type, pixels, offset);
        }
    }

    // 647 jaggl/OpenGL.glReadPixelsub(IIIIII[BI)V / OpenGL.glReadPixelsub
    glReadPixelsub(x: number, y: number, width: number, height: number, format: number, type: number, pixels: Uint8Array | Int8Array, offset: number): void {
        if (this.device !== null && this.getExt().glReadPixelsub !== undefined) {
            requireNonNull(this.getExt().glReadPixelsub).call(this.device, x, y, width, height, format, type, pixels, offset);
        }
    }

    // 647 jaggl/OpenGL.glLineWidth(F)V / OpenGL.glLineWidth
    glLineWidth(width: number): void {
        if (this.device !== null && this.getExt().glLineWidth !== undefined) {
            requireNonNull(this.getExt().glLineWidth).call(this.device, width);
        }
    }

    // 647 jaggl/OpenGL.glFinish()V / OpenGL.glFinish
    glFinish(): void {
        this.record('glFinish()');
        if (this.device !== null && this.getExt().glFinish !== undefined) {
            requireNonNull(this.getExt().glFinish).call(this.device);
        }
    }

    // 647 jaggl/OpenGL.glFlush()V / OpenGL.glFlush
    glFlush(): void {
        this.record('glFlush()');
        if (this.device !== null && this.getExt().glFlush !== undefined) {
            requireNonNull(this.getExt().glFlush).call(this.device);
        }
    }

    // 647 jaggl/OpenGL.glCopyPixels(IIIII)V / OpenGL.glCopyPixels
    glCopyPixels(x: number, y: number, width: number, height: number, type: number): void {
        this.record(`glCopyPixels(${x},${y},${width},${height},${type})`);
        if (this.device !== null && this.getExt().glCopyPixels !== undefined) {
            requireNonNull(this.getExt().glCopyPixels).call(this.device, x, y, width, height, type);
        }
    }

    // 647 jaggl/OpenGL.glRasterPos2i(II)V / OpenGL.glRasterPos2i
    glRasterPos2i(x: number, y: number): void {
        this.record(`glRasterPos2i(${x},${y})`);
        if (this.device !== null && this.getExt().glRasterPos2i !== undefined) {
            requireNonNull(this.getExt().glRasterPos2i).call(this.device, x, y);
        }
    }

    // 647 jaggl/OpenGL.glPolygonMode(II)V / OpenGL.glPolygonMode
    glPolygonMode(face: number, mode: number): void {
        this.record(`glPolygonMode(${face},${mode})`);
        if (this.device !== null && this.getExt().glPolygonMode !== undefined) {
            requireNonNull(this.getExt().glPolygonMode).call(this.device, face, mode);
        }
    }

    // 647 jaggl/OpenGL.glColorMaterial(II)V / OpenGL.glColorMaterial
    glColorMaterial(face: number, mode: number): void {
        this.record(`glColorMaterial(${face},${mode})`);
        if (this.device !== null && this.getExt().glColorMaterial !== undefined) {
            requireNonNull(this.getExt().glColorMaterial).call(this.device, face, mode);
        }
    }

    // 647 jaggl/OpenGL.glHint(II)V / OpenGL.glHint
    glHint(target: number, mode: number): void {
        this.record(`glHint(${target},${mode})`);
        if (this.device !== null && this.getExt().glHint !== undefined) {
            requireNonNull(this.getExt().glHint).call(this.device, target, mode);
        }
    }

    // 647 jaggl/OpenGL.glPointSize(F)V / OpenGL.glPointSize
    glPointSize(size: number): void {
        if (this.device !== null && this.getExt().glPointSize !== undefined) {
            requireNonNull(this.getExt().glPointSize).call(this.device, size);
        }
    }

    // 647 jaggl/OpenGL.glPushAttrib(I)V / OpenGL.glPushAttrib
    glPushAttrib(mask: number): void {
        if (this.device !== null && this.getExt().glPushAttrib !== undefined) {
            requireNonNull(this.getExt().glPushAttrib).call(this.device, mask);
        }
    }

    // 647 jaggl/OpenGL.glPopAttrib()V / OpenGL.glPopAttrib
    glPopAttrib(): void {
        if (this.device !== null && this.getExt().glPopAttrib !== undefined) {
            requireNonNull(this.getExt().glPopAttrib).call(this.device);
        }
    }

    // 647 jaggl/OpenGL.glGetFloatv(I[FI)V / OpenGL.glGetFloatv
    glGetFloatv(pname: number, params: Float32Array, offset: number): void {
        if (this.device !== null && this.getExt().glGetFloatv !== undefined) {
            requireNonNull(this.getExt().glGetFloatv).call(this.device, pname, params, offset);
        }
    }

    // 647 jaggl/OpenGL.glNormal3f(FFF)V / OpenGL.glNormal3f
    glNormal3f(nx: number, ny: number, nz: number): void {
        if (this.device !== null) {
            const ext = this.getExt();
            if (ext.glNormal3f !== undefined) {
                ext.glNormal3f(nx, ny, nz);
            }
        }
    }

    // 647 jaggl/OpenGL.glPixelTransferf(IF)V / OpenGL.glPixelTransferf
    glPixelTransferf(pname: number, param: number): void {
        if (this.device !== null && this.getExt().glPixelTransferf !== undefined) {
            requireNonNull(this.getExt().glPixelTransferf).call(this.device, pname, param);
        }
    }

    // 647 jaggl/OpenGL.glTexCoord3f(FFF)V / OpenGL.glTexCoord3f
    glTexCoord3f(s: number, t: number, r: number): void {
        if (this.device !== null && this.getExt().glTexCoord3f !== undefined) {
            requireNonNull(this.getExt().glTexCoord3f).call(this.device, s, t, r);
        }
    }

    // 647 jaggl/OpenGL.glTexCoord3i(III)V / OpenGL.glTexCoord3i
    glTexCoord3i(s: number, t: number, r: number): void {
        if (this.device !== null && this.getExt().glTexCoord3i !== undefined) {
            requireNonNull(this.getExt().glTexCoord3i).call(this.device, s, t, r);
        }
    }

    // 647 jaggl/OpenGL.glMultiTexCoord3i(IIII)V / OpenGL.glMultiTexCoord3i
    glMultiTexCoord3i(target: number, s: number, t: number, r: number): void {
        if (this.device !== null && this.getExt().glMultiTexCoord3i !== undefined) {
            requireNonNull(this.getExt().glMultiTexCoord3i).call(this.device, target, s, t, r);
        }
    }

    // 647 jaggl/OpenGL.glProgramRawARB(II[B)V / OpenGL.glProgramRawARB
    // The program's text as bytes (GLX loads the cache's programs this way): the same as glProgramStringARB.
    glProgramRawARB(target: number, format: number, program: Uint8Array | Int8Array): void {
        let source = '';
        for (let i = 0; i < program.length; i++) {
            source += String.fromCharCode(program[i] & 0xff);
        }
        this.glProgramStringARB(target, format, source);
    }

    // 647 jaggl/OpenGL.glGetTexImagei(IIII[II)V / OpenGL.glGetTexImagei
    glGetTexImagei(target: number, level: number, format: number, type: number, pixels: Int32Array, offset: number): void {
        this.record(`glGetTexImagei(${target},${level},${format},${type})`);
        if (this.device !== null && this.getExt().glGetTexImagei !== undefined) {
            requireNonNull(this.getExt().glGetTexImagei).call(this.device, target, level, format, type, pixels, offset);
        }
    }
}

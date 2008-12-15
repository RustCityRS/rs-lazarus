// Copied by rs-lazarus from its std/src/gpu/GraphicsDriver.ts into the RuneScape 2 (rev 525) client
// (built 2008-12-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { TranslatedProgram } from './TranslatedProgram';
import type { GL, JoglArbShaderMethod } from '../javax/media/opengl/GL';

// Driver operations beyond GL that the native GL/D3D bindings (jaggl, jagdx) use.
interface GraphicsDriver extends Omit<GL, JoglArbShaderMethod> {
    glVertex3f?(x: number, y: number, z: number): void;
    blendCubeMaps?(first: number, second: number, factor: number, output: number): void;
    setPointLightRange?(slot: number, range: number): void;
    setTextureCoordinateIndex?(stage: number, index: number): void;
    /** jaggl: `texture` is a GL_ARB_texture_rectangle texture (stored as a 2D texture; see WebGpuGL). */
    markRectangleTexture?(texture: number): void;
    drawDirect3DIndices?(primitive: number, baseVertex: number, firstIndex: number, primitiveCount: number, indexBytes?: number): void;
    /** jagdx: the shaders indexed draws run in place of fixed-function vertex processing, or null. */
    setDirect3DProgram?(program: TranslatedProgram | null): void;
    /** jagdx: the bound program's registers changed. */
    direct3DConstantsChanged?(): void;
    /** The bytes of buffer object `name` (jagdx reads them back to lock a buffer). */
    bufferBytes?(name: number): Uint8Array | null;
}

/**
 * Presents a `bigint`-handle WebGPU GL driver through the JOGL 1.1 `GL` interface, where ARB
 * shader/program handles are 32-bit `number`s and `glShaderSourceARB` takes a string array.
 */
export function toJoglView(driver: {
    glCreateProgramObjectARB(): bigint;
    glCreateShaderObjectARB(shaderType: number): bigint;
    glShaderSourceARB(shader: bigint, source: string): void;
    glCompileShaderARB(shader: bigint): void;
    glAttachObjectARB(program: bigint, shader: bigint): void;
    glDetachObjectARB(program: bigint, shader: bigint): void;
    glLinkProgramARB(program: bigint): void;
    glDeleteObjectARB(obj: bigint): void;
    glUseProgramObjectARB(program: bigint): void;
    glGetObjectParameterivARB(obj: bigint, pname: number, params: Int32Array, offset: number): void;
    glGetInfoLogARB(obj: bigint, maxLength: number, length: Int32Array | null, lengthOffset: number, infoLog: Uint8Array | Int8Array, infoLogOffset: number): void;
    glGetUniformLocationARB(program: bigint, name: string): number;
}): GL {
    const view = Object.create(driver) as GL;
    view.glCreateProgramObjectARB = () => Number(driver.glCreateProgramObjectARB()) | 0;
    view.glCreateShaderObjectARB = (shaderType) => Number(driver.glCreateShaderObjectARB(shaderType)) | 0;
    view.glShaderSourceARB = (shaderObj, count, strings, lengths, lengthsOffset) => {
        if (!strings) return;
        let combined = '';
        const n = Math.min(count | 0, strings.length);
        for (let i = 0; i < n; i++) {
            const part = strings[i] ?? '';
            const len = lengths !== null ? lengths[(lengthsOffset | 0) + i] : -1;
            combined += len >= 0 && len < part.length ? part.slice(0, len) : part;
        }
        driver.glShaderSourceARB(BigInt(shaderObj >>> 0), combined);
    };
    view.glCompileShaderARB = (shaderObj) => driver.glCompileShaderARB(BigInt(shaderObj >>> 0));
    view.glAttachObjectARB = (containerObj, obj) => driver.glAttachObjectARB(BigInt(containerObj >>> 0), BigInt(obj >>> 0));
    view.glDetachObjectARB = (containerObj, attachedObj) => driver.glDetachObjectARB(BigInt(containerObj >>> 0), BigInt(attachedObj >>> 0));
    view.glLinkProgramARB = (programObj) => driver.glLinkProgramARB(BigInt(programObj >>> 0));
    view.glDeleteObjectARB = (obj) => driver.glDeleteObjectARB(BigInt(obj >>> 0));
    view.glUseProgramObjectARB = (programObj) => driver.glUseProgramObjectARB(BigInt(programObj >>> 0));
    view.glGetObjectParameterivARB = (obj, pname, params, offset) => {
        if (params !== null) driver.glGetObjectParameterivARB(BigInt(obj >>> 0), pname, params, offset);
    };
    view.glGetInfoLogARB = (obj, maxLength, length, lengthOffset, infoLog, infoLogOffset) => {
        if (infoLog !== null) driver.glGetInfoLogARB(BigInt(obj >>> 0), maxLength, length, lengthOffset, infoLog, infoLogOffset);
    };
    view.glGetUniformLocation = (program, name) => name === null ? -1 : driver.glGetUniformLocationARB(BigInt(program >>> 0), name);
    return view;
}

export type { GraphicsDriver as default };

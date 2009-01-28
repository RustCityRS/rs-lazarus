// Copied by rs-lazarus from its std/src/gpu/GraphicsDriver.ts into the RuneScape 530 client (built
// 2009-01-28), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { TranslatedProgram } from './TranslatedProgram';
import type { GL } from './GlTypes';

// Driver operations beyond GL that the native GL/D3D bindings (jaggl, jagdx) use.
interface GraphicsDriver extends GL {
    glNormal3f?(x: number, y: number, z: number): void;
    glVertex3f?(x: number, y: number, z: number): void;
    glDrawArrays?(mode: number, first: number, count: number): void;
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

export type { GraphicsDriver as default };

// Copied by rs-lazarus from its std/src/gpu/GlState.ts into the RuneScape 2 (rev 727) client (built
// 2012-07-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E } from './GlEnums';
import type { TextureObject } from './TextureObject';
import type Buffer from '../java/nio/Buffer';

// GlState: the WebGPU driver's mirror of OpenGL compatibility-profile state. Host code, not a Java port.
//
// It follows real GL 1.3/2.1 compatibility-profile semantics. Initial values are the GL spec's. GL errors never throw
// here: a failing command sets the sticky error (as glGetError would report it) and changes nothing, as GL does. Enum
// values outside the supported inventory are rejected earlier, by WebGpuGL, with GlUnsupported.
//
// Numerics. Matrices are column-major Float32Array(16) (GL's memory order). Each transform is computed in double
// and the result rounded to binary32, which is how a GL driver stores them; no Java-visible value depends on it.
// Values set from float[] arguments are copied as raw bits (NaN payloads kept).

export type Mat4 = Float32Array;

// Sixteen finite binary32 values always have a finite sum in binary64.
function finiteMatrix(m: Mat4): boolean {
    return Number.isFinite(m[0] + m[1] + m[2] + m[3] + m[4] + m[5] + m[6] + m[7] + m[8] + m[9] + m[10] + m[11] + m[12] + m[13] + m[14] + m[15]);
}

export function identity(): Mat4 {
    const m = new Float32Array(16);
    m[0] = m[5] = m[10] = m[15] = 1;
    return m;
}

// out = a * b (column-major), computed in double, stored as binary32. out may alias a or b.
export function multiply(out: Mat4, a: ArrayLike<number>, b: ArrayLike<number>, product = new Float64Array(16)): Mat4 {
    for (let c = 0; c < 4; c++) {
        const column = c * 4;
        const x = b[column],
            y = b[column + 1],
            z = b[column + 2],
            w = b[column + 3];
        for (let row = 0; row < 4; row++) {
            product[column + row] = 0 + a[row] * x + a[4 + row] * y + a[8 + row] * z + a[12 + row] * w;
        }
    }
    out.set(product);
    return out;
}

// The inverse of m in double, or null when m is singular.
export function invert(m: ArrayLike<number>, inv = new Float64Array(16)): Float64Array | null {
    const a = m;
    // Fast exact affine path: bottom row is [0, 0, 0, 1] with finite translation (true for all GL modelviews).
    if (a[3] === 0 && a[7] === 0 && a[11] === 0 && a[15] === 1 && Number.isFinite(a[12] + a[13] + a[14])) {
        const m0 = a[0],
            m1 = a[1],
            m2 = a[2];
        const m4 = a[4],
            m5 = a[5],
            m6 = a[6];
        const m8 = a[8],
            m9 = a[9],
            m10 = a[10];
        const c0 = m5 * m10 - m9 * m6;
        const c4 = m8 * m6 - m4 * m10;
        const c8 = m4 * m9 - m8 * m5;
        const det = m0 * c0 + m1 * c4 + m2 * c8;
        if (det === 0 || !Number.isFinite(det)) return null;
        const c1 = m9 * m2 - m1 * m10;
        const c5 = m0 * m10 - m8 * m2;
        const c9 = m8 * m1 - m0 * m9;
        const c2 = m1 * m6 - m5 * m2;
        const c6 = m4 * m2 - m0 * m6;
        const c10 = m0 * m5 - m4 * m1;
        const tx = a[12],
            ty = a[13],
            tz = a[14];
        inv[0] = c0 / det;
        inv[1] = c1 / det;
        inv[2] = c2 / det;
        inv[3] = 0;
        inv[4] = c4 / det;
        inv[5] = c5 / det;
        inv[6] = c6 / det;
        inv[7] = 0;
        inv[8] = c8 / det;
        inv[9] = c9 / det;
        inv[10] = c10 / det;
        inv[11] = 0;
        inv[12] = -(tx * c0 + ty * c4 + tz * c8) / det;
        inv[13] = -(tx * c1 + ty * c5 + tz * c9) / det;
        inv[14] = -(tx * c2 + ty * c6 + tz * c10) / det;
        inv[15] = 1;
        return inv;
    }
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15] + a[9] * a[7] * a[14] + a[13] * a[6] * a[11] - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15] - a[8] * a[7] * a[14] - a[12] * a[6] * a[11] + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15] + a[8] * a[7] * a[13] + a[12] * a[5] * a[11] - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14] - a[8] * a[6] * a[13] - a[12] * a[5] * a[10] + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15] - a[9] * a[3] * a[14] - a[13] * a[2] * a[11] + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15] + a[8] * a[3] * a[14] + a[12] * a[2] * a[11] - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15] - a[8] * a[3] * a[13] - a[12] * a[1] * a[11] + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14] + a[8] * a[2] * a[13] + a[12] * a[1] * a[10] - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15] + a[5] * a[3] * a[14] + a[13] * a[2] * a[7] - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15] - a[4] * a[3] * a[14] - a[12] * a[2] * a[7] + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15] + a[4] * a[3] * a[13] + a[12] * a[1] * a[7] - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14] - a[4] * a[2] * a[13] - a[12] * a[1] * a[6] + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11] - a[5] * a[3] * a[10] - a[9] * a[2] * a[7] + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11] + a[4] * a[3] * a[10] + a[8] * a[2] * a[7] - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11] - a[4] * a[3] * a[9] - a[8] * a[1] * a[7] + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10] + a[4] * a[2] * a[9] + a[8] * a[1] * a[6] - a[8] * a[2] * a[5];
    const det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    if (det === 0 || !Number.isFinite(det)) return null;
    for (let i = 0; i < 16; i++) inv[i] /= det;
    return inv;
}

// m * v for a column vector v (4 components), in double, stored as binary32.
export function transformPoint(m: ArrayLike<number>, v: ArrayLike<number>, out: Float32Array = new Float32Array(4)): Float32Array {
    const x = v[0],
        y = v[1],
        z = v[2],
        w = v[3];
    for (let row = 0; row < 4; row++) out[row] = m[row] * x + m[4 + row] * y + m[8 + row] * z + m[12 + row] * w;
    return out;
}

// Copies count binary32 values from src[offset..] as raw bits (NaN payloads kept). Throws RangeError when the source
// does not hold them: the native driver would read past the Java array.
export function copyFloatBits(dst: Float32Array, src: Float32Array, offset: number, count: number): void {
    if (offset < 0 || offset + count > src.length) throw new RangeError('GL read ' + count + ' floats at ' + offset + ' of a float[' + src.length + ']');
    if (offset === 0 && count === src.length && count <= dst.length) {
        dst.set(src);
        return;
    }
    new Uint32Array(dst.buffer, dst.byteOffset, count).set(new Uint32Array(src.buffer, src.byteOffset + offset * 4, count));
}

// Copies count binary32 values from src[offset..] as raw bits (NaN payloads and -0 preserved), returning
// whether any element changed so callers can skip spurious revision bumps on redundant GL state updates.
export function copyFloatBitsChanged(dst: Float32Array, src: Float32Array, offset: number, count: number): boolean {
    if (offset < 0 || offset + count > src.length) throw new RangeError('GL read ' + count + ' floats at ' + offset + ' of a float[' + src.length + ']');
    let i = 0;
    for (; i < count; i++) {
        const v = src[offset + i];
        if (!Object.is(dst[i], v) || v !== v) break;
    }
    if (i === count) return false;
    for (let j = i; j < count; j++) {
        const v = src[offset + j];
        if (v !== v) {
            new Uint32Array(dst.buffer, dst.byteOffset, count).set(new Uint32Array(src.buffer, src.byteOffset + offset * 4, count));
            return true;
        }
        dst[j] = v;
    }
    return true;
}

export function vec4(x: number, y: number, z: number, w: number): Float32Array {
    return Float32Array.of(x, y, z, w);
}

function clamp01(v: number): number {
    return v < 0 ? 0 : v > 1 ? 1 : v;
}

export class TexEnvState {
    private cachedShaderKey: string | null = null;
    private cachedCombinerKey: string | null = null;
    private idTable?: Map<string, number>;
    private combinerId = 0;
    private readonly combinerValues: number[] = [];
    private readonly recentCombiners: { values: number[]; key: string }[] = [];
    private nextCombiner = 0;
    private readsConstant = false;
    mode: number = E.GL_MODULATE;
    readonly color = vec4(0, 0, 0, 0);
    combineRgb: number = E.GL_MODULATE;
    combineAlpha: number = E.GL_MODULATE;
    readonly sourceRgb = Int32Array.of(E.GL_TEXTURE, E.GL_PREVIOUS, E.GL_CONSTANT);
    readonly sourceAlpha = Int32Array.of(E.GL_TEXTURE, E.GL_PREVIOUS, E.GL_CONSTANT);
    readonly operandRgb = Int32Array.of(E.GL_SRC_COLOR, E.GL_SRC_COLOR, E.GL_SRC_ALPHA);
    readonly operandAlpha = Int32Array.of(E.GL_SRC_ALPHA, E.GL_SRC_ALPHA, E.GL_SRC_ALPHA);
    rgbScale = 1;
    alphaScale = 1;

    invalidateShaderKey(colorOnly = false): void {
        this.cachedShaderKey = null;
        if (!colorOnly) {
            this.cachedCombinerKey = null;
            this.combinerId = 0;
        }
    }

    // Indexed shaders read constant colour from uniforms. Prewarmed and live GL states
    // with the same active combiner share a small ID in the owning renderer.
    indexedCombinerId(ids: Map<string, number>): number {
        if (this.combinerId !== 0 && this.idTable === ids) {
            return this.combinerId;
        }
        const key = this.shaderKey(false);
        let id = ids.get(key);
        if (id === undefined) {
            id = ids.size + 1;
            ids.set(key, id);
        }
        this.idTable = ids;
        return (this.combinerId = id);
    }

    usesConstantColor(): boolean {
        this.shaderKey(false);
        return this.readsConstant;
    }

    // Only operands consumed by the active combiner affect its WGSL. A changing, unused constant
    // colour must not allocate a new pipeline on every water or lighting update.
    shaderKey(includeColor = true): string {
        if (this.cachedCombinerKey === null) {
            this.cachedCombinerKey = this.combinerKey();
        }
        if (!includeColor || !this.readsConstant) {
            return this.cachedCombinerKey;
        }
        return (this.cachedShaderKey ??= this.cachedCombinerKey + ',' + this.color.join(','));
    }

    private combinerKey(): string {
        this.readsConstant = false;
        if (this.mode !== E.GL_COMBINE) {
            return String(this.mode);
        }
        const values = this.combinerValues;
        values[0] = this.mode;
        values[1] = this.combineRgb;
        values[2] = this.combineAlpha;
        values[3] = this.rgbScale;
        values[4] = this.alphaScale;
        let used = 5;
        for (let channel = 0; channel < 2; channel++) {
            const op = channel === 0 ? this.combineRgb : this.combineAlpha;
            const source = channel === 0 ? this.sourceRgb : this.sourceAlpha;
            const operand = channel === 0 ? this.operandRgb : this.operandAlpha;
            const count = op === E.GL_REPLACE ? 1 : op === E.GL_INTERPOLATE ? 3 : 2;
            for (let i = 0; i < count; i++) {
                values[used++] = source[i];
                values[used++] = operand[i];
                if (source[i] === E.GL_CONSTANT) {
                    this.readsConstant = true;
                }
            }
        }
        // Alternating textured and untextured model groups repeatedly restore the same few
        // combiners. Reuse their shader keys without allocating an operand array and string.
        for (const recent of this.recentCombiners) {
            if (recent.values.length !== used) {
                continue;
            }
            let i = 0;
            while (i < used && values[i] === recent.values[i]) {
                i++;
            }
            if (i === used) {
                return recent.key;
            }
        }
        values.length = used;
        const key = values.join(',');
        this.recentCombiners[this.nextCombiner] = { values: values.slice(), key };
        this.nextCombiner = (this.nextCombiner + 1) & 7;
        return key;
    }
}

export class TexGenState {
    mode: number = E.GL_EYE_LINEAR;
    readonly objectPlane: Float32Array;
    readonly eyePlane: Float32Array;

    constructor(coord: number) {
        // GL initial planes: S = (1,0,0,0), T = (0,1,0,0), R = Q = 0. The initial eye planes are not transformed.
        this.objectPlane = vec4(coord === 0 ? 1 : 0, coord === 1 ? 1 : 0, 0, 0);
        this.eyePlane = vec4(coord === 0 ? 1 : 0, coord === 1 ? 1 : 0, 0, 0);
    }
}

// Texture targets a unit binds and enables, in GL's priority order (highest first).
export const TEXTURE_TARGETS = [E.GL_TEXTURE_CUBE_MAP, E.GL_TEXTURE_3D, E.GL_TEXTURE_2D, E.GL_TEXTURE_1D] as const;
export type TextureTarget = (typeof TEXTURE_TARGETS)[number];

export function isTextureTarget(target: number): target is TextureTarget {
    return target === E.GL_TEXTURE_1D || target === E.GL_TEXTURE_2D || target === E.GL_TEXTURE_3D || target === E.GL_TEXTURE_CUBE_MAP;
}

// Slot index for the 4 texture targets (priority order matches bit position: 0=1D, 1=2D, 2=3D, 3=CUBE_MAP).
export function textureTargetSlot(target: TextureTarget): number {
    return target === E.GL_TEXTURE_2D ? 1 : target === E.GL_TEXTURE_CUBE_MAP ? 3 : target === E.GL_TEXTURE_3D ? 2 : 0;
}

const SELECTED_BY_MASK: readonly (TextureTarget | 0)[] = [
    0,
    E.GL_TEXTURE_1D,
    E.GL_TEXTURE_2D,
    E.GL_TEXTURE_2D,
    E.GL_TEXTURE_3D,
    E.GL_TEXTURE_3D,
    E.GL_TEXTURE_3D,
    E.GL_TEXTURE_3D,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP,
    E.GL_TEXTURE_CUBE_MAP
];
const SLOT_BY_MASK = Int8Array.of(-1, 0, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3);

export const TEXGEN_CAPS = [E.GL_TEXTURE_GEN_S, E.GL_TEXTURE_GEN_T, E.GL_TEXTURE_GEN_R, E.GL_TEXTURE_GEN_Q] as const;

class TextureTargetEnables extends Map<TextureTarget, boolean> {
    mask = 0;
    selected: TextureTarget | 0 = 0;
    selectedSlot = -1;

    constructor() {
        super();
        for (const target of TEXTURE_TARGETS) {
            super.set(target, false);
        }
    }

    override set(target: TextureTarget, enabled: boolean): this {
        const bit = 1 << textureTargetSlot(target);
        const next = enabled ? this.mask | bit : this.mask & ~bit;
        if (next !== this.mask) {
            this.mask = next;
            this.selected = SELECTED_BY_MASK[next];
            this.selectedSlot = SLOT_BY_MASK[next];
            super.set(target, enabled);
        }
        return this;
    }

    override delete(target: TextureTarget): boolean {
        const deleted = super.delete(target);
        if (deleted) {
            this.mask &= ~(1 << textureTargetSlot(target));
            this.selected = SELECTED_BY_MASK[this.mask];
            this.selectedSlot = SLOT_BY_MASK[this.mask];
        }
        return deleted;
    }

    override clear(): void {
        super.clear();
        this.mask = 0;
        this.selected = 0;
        this.selectedSlot = -1;
    }
}

export class TextureUnitState {
    // Enables of TEXTURE_1D/2D/3D/CUBE_MAP (keyed by target) and TEXTURE_GEN_S/T/R/Q (index 0..3).
    readonly targetEnabled = new TextureTargetEnables();
    readonly genEnabled = [false, false, false, false];
    readonly gen = [new TexGenState(0), new TexGenState(1), new TexGenState(2), new TexGenState(3)];
    readonly env = new TexEnvState();
    // Bound texture name per target (0 is the target's default texture object).
    readonly binding = new Map<TextureTarget, number>(TEXTURE_TARGETS.map(t => [t, 0]));
    // Direct TextureObject references indexed by textureTargetSlot(target); null means default texture (name 0).
    readonly boundObjects: (TextureObject | null)[] = [null, null, null, null];
    readonly matrixStack: Mat4[] = [identity()];
    // Conservative fast path for 2D GL texcoords. Arbitrary matrix operations clear it.
    textureMatrixIsIdentity = true;
    readonly texCoord = vec4(0, 0, 0, 1);

    constructor(public coordinateIndex: number) {
    }
}

export class LightState {
    readonly ambient = vec4(0, 0, 0, 1);
    readonly diffuse: Float32Array;
    readonly specular: Float32Array;
    // Eye-space position: GL transforms POSITION by the modelview current when it is specified.
    readonly position = vec4(0, 0, 1, 0);
    readonly spotDirection = vec4(0, 0, -1, 0);
    spotExponent = 0;
    spotCutoff = 180;
    constantAttenuation = 1;
    linearAttenuation = 0;
    quadraticAttenuation = 0;
    range = -1;

    constructor(index: number) {
        this.diffuse = index === 0 ? vec4(1, 1, 1, 1) : vec4(0, 0, 0, 1);
        this.specular = index === 0 ? vec4(1, 1, 1, 1) : vec4(0, 0, 0, 1);
    }
}

export class FogState {
    mode: number = E.GL_EXP;
    density = 1;
    start = 0;
    end = 1;
    index = 0;
    readonly color = vec4(0, 0, 0, 0);

    copyFrom(o: FogState): void {
        this.mode = o.mode;
        this.density = o.density;
        this.start = o.start;
        this.end = o.end;
        this.index = o.index;
        this.color.set(o.color);
    }
}

export class MaterialState {
    readonly ambient = vec4(0.2, 0.2, 0.2, 1);
    readonly diffuse = vec4(0.8, 0.8, 0.8, 1);
    readonly specular = vec4(0, 0, 0, 1);
    readonly emission = vec4(0, 0, 0, 1);
    shininess = 0;
}

const FLOAT_FORMATS: readonly GPUVertexFormat[] = ['float32', 'float32', 'float32x2', 'float32x3', 'float32x4'];

/** OpenGL 2.1 §2.8, byte width of a component in a client vertex array. */
export function vertexComponentBytes(type: number): number {
    if (type === E.GL_FLOAT || type === E.GL_INT || type === E.GL_UNSIGNED_INT) return 4;
    if (type === E.GL_SHORT || type === E.GL_UNSIGNED_SHORT) return 2;
    return type === E.GL_DOUBLE ? 8 : 1;
}

// A client array pointer. GL captures the ARRAY_BUFFER binding when the pointer is specified: with a buffer bound, the
// pointer is a byte offset into it; otherwise it addresses client memory (a TS NIO Buffer, read from its position).
export class ArrayPointer {
    enabled = false;
    bgra = false;
    normalized = true;
    size = 4;
    type: number = E.GL_FLOAT;
    stride = 0;
    buffer = 0;
    offset = 0;
    client: Buffer | null = null;
    clientPosition = 0;

    // OpenGL 2.1 ?2.8, byte size of one component of a vertex attribute.
    get componentBytes(): number {
        return vertexComponentBytes(this.type);
    }

    // OpenGL 2.1 ?2.8, formats WebGPU can consume directly as floating-point attributes.
    get directFormat(): GPUVertexFormat | undefined {
        if (this.type === E.GL_FLOAT) {
            return FLOAT_FORMATS[this.size];
        }
        if (this.type === E.GL_UNSIGNED_BYTE && this.normalized && this.size === 4) {
            return this.bgra ? 'unorm8x4-bgra' : 'unorm8x4';
        }
        return undefined;
    }

    // OpenGL 2.1 table 2.9, conversion for attributes requiring a packed float stream.
    component(view: DataView, at: number): number {
        if (this.type === E.GL_FLOAT) {
            return view.getFloat32(at, true);
        }
        if (this.type === E.GL_DOUBLE) {
            return view.getFloat64(at, true);
        }
        const signed = this.type === E.GL_BYTE || this.type === E.GL_SHORT || this.type === E.GL_INT;
        const bytes = this.componentBytes;
        const value = bytes === 1 ? (signed ? view.getInt8(at) : view.getUint8(at))
            : bytes === 2 ? (signed ? view.getInt16(at, true) : view.getUint16(at, true))
                : signed ? view.getInt32(at, true) : view.getUint32(at, true);
        return this.normalized ? Math.max(-1, value / (2 ** (bytes * 8 - Number(signed)) - 1)) : value;
    }

    set(size: number, type: number, stride: number, buffer: number, offset: number, client: Buffer | null): void {
        this.bgra = false;
        this.size = size;
        this.type = type;
        this.stride = stride;
        this.buffer = buffer;
        this.offset = offset;
        this.client = client;
        this.clientPosition = client?.position() ?? 0;
    }
}

// The 8 GL lights. The jar uses LIGHT0, LIGHT1 and LIGHT4..7 (jf addresses them as n + 16388).
export const LIGHT_COUNT = 8;

// Indexed draws read these fixed-function enables together. Update the bit mask when GL
// changes state, including attribute-stack restores, while retaining the original enum map.
export const enum ServerFlag {
    Cull = 1,
    Lighting = 2,
    ColorMaterial = 4,
    Fog = 8,
    Depth = 16,
    Alpha = 32,
    Blend = 64,
    Scissor = 128,
    Light0 = 256,
    VertexProgram = 65536,
    FragmentProgram = 131072,
    AlphaToCoverage = 262144
}

const serverFlags = new Map<number, number>([
    [E.GL_CULL_FACE, ServerFlag.Cull],
    [E.GL_LIGHTING, ServerFlag.Lighting],
    [E.GL_COLOR_MATERIAL, ServerFlag.ColorMaterial],
    [E.GL_FOG, ServerFlag.Fog],
    [E.GL_DEPTH_TEST, ServerFlag.Depth],
    [E.GL_ALPHA_TEST, ServerFlag.Alpha],
    [E.GL_BLEND, ServerFlag.Blend],
    [E.GL_SCISSOR_TEST, ServerFlag.Scissor]
]);
for (let i = 0; i < LIGHT_COUNT; i++) serverFlags.set(E.GL_LIGHT0 + i, ServerFlag.Light0 << i);
serverFlags.set(E.GL_VERTEX_PROGRAM_ARB, ServerFlag.VertexProgram);
serverFlags.set(E.GL_FRAGMENT_PROGRAM_ARB, ServerFlag.FragmentProgram);
// GL_MULTISAMPLE only affects rasterization and sample coverage.
serverFlags.set(E.GL_MULTISAMPLE, 0);
serverFlags.set(E.GL_SAMPLE_ALPHA_TO_COVERAGE, ServerFlag.AlphaToCoverage);
serverFlags.set(E.GL_STENCIL_TEST, 0);
export const SERVER_CAPS: readonly number[] = [...serverFlags.keys()];

class ServerEnables extends Map<number, boolean> {
    mask = 0;

    constructor() {
        super();
        // Every capability starts disabled except GL_MULTISAMPLE.
        for (const cap of SERVER_CAPS) {
            super.set(cap, cap === E.GL_MULTISAMPLE);
        }
    }

    override set(cap: number, enabled: boolean): this {
        const bit = serverFlags.get(cap) ?? 0;
        this.mask = enabled ? this.mask | bit : this.mask & ~bit;
        return super.set(cap, enabled);
    }

    override delete(cap: number): boolean {
        this.mask &= ~(serverFlags.get(cap) ?? 0);
        return super.delete(cap);
    }

    override clear(): void {
        this.mask = 0;
        super.clear();
    }
}

interface EnableSnapshot {
    readonly server: Map<number, boolean>;
    readonly units: { readonly targets: Map<TextureTarget, boolean>; readonly gen: boolean[] }[];
}

interface AttribEntry {
    readonly mask: number;
    readonly enables: EnableSnapshot | null;
    readonly fogEnabled: boolean | null;
    readonly fog: FogState | null;
    readonly viewport: Int32Array | null;
    readonly depthNear: number;
    readonly depthFar: number;
}

export const MODELVIEW_STACK_DEPTH = 32;
export const PROJECTION_STACK_DEPTH = 4;
export const TEXTURE_STACK_DEPTH = 10;
export const ATTRIB_STACK_DEPTH = 16;
// ARB_vertex_program: MAX_PROGRAM_LOCAL_PARAMETERS_ARB for vertex programs is at least 96.
export const PROGRAM_LOCAL_PARAMETERS = 96;

export default class GlState {
    // Modelview/projection occupy a contiguous prefix of the indexed shader's uniform block.
    // Texture matrices share the revision used by material, light, fog and other uniforms.
    transformRevision = 0;
    uniformRevision = 0;
    readonly unitCount: number;
    error: number = E.GL_NO_ERROR;
    // Server enables (SERVER_CAPS); texture enables live in the units.
    readonly enabled = new ServerEnables();
    matrixMode: number = E.GL_MODELVIEW;
    readonly modelviewStack: Mat4[] = [identity()];
    private readonly matrixProduct = new Float64Array(16);
    private readonly orthoWork = new Float64Array(16);
    private readonly rasterInput = new Float32Array(4);
    private readonly rasterEye = new Float32Array(4);
    private readonly rasterClip = new Float32Array(4);
    private readonly xRotation = { angle: NaN, cos: 0, sin: 0 };
    private readonly yRotation = { angle: NaN, cos: 0, sin: 0 };
    private readonly inverseSource = new Uint32Array(16);
    private readonly matrixWords = new WeakMap<Mat4, Uint32Array>();
    modelviewVersion = 0;
    projectionVersion = 0;
    private inverseVersion = -1;
    private lastModelviewMat: Mat4 | null = null;
    private lastModelviewWords: Uint32Array | null = null;
    private inverseModelview: Float64Array | null = null;
    private inverseWork?: Float64Array<ArrayBuffer>;
    private vectorWork?: Float32Array<ArrayBuffer>;
    private readonly freeMatrices: Mat4[] = [];
    readonly projectionStack: Mat4[] = [identity()];
    activeTexture = 0; // unit index (ACTIVE_TEXTURE - TEXTURE0)
    clientActiveTexture = 0;
    readonly units: TextureUnitState[];
    readonly viewport = Int32Array.of(0, 0, 0, 0);
    readonly scissor = Int32Array.of(0, 0, 0, 0);
    readonly clearColor = vec4(0, 0, 0, 0);
    clearDepth = 1;
    depthNear = 0;
    depthFar = 1;
    depthFunc: number = E.GL_LESS;
    colorMask = 15;
    depthMask = true;
    blendSrc: number = E.GL_ONE;
    blendDst: number = E.GL_ZERO;
    blendSrcAlpha: number = E.GL_ONE;
    blendDstAlpha: number = E.GL_ZERO;
    blendOp: GPUBlendOperation = 'add';
    readonly blendColor = vec4(0, 0, 0, 0);
    stencilFunc: number = E.GL_ALWAYS;
    stencilMask = -1;
    stencilFail: number = E.GL_KEEP;
    stencilDepthFail: number = E.GL_KEEP;
    stencilDepthPass: number = E.GL_KEEP;
    alphaFunc: number = E.GL_ALWAYS;
    alphaRef = 0;
    cullFaceMode: number = E.GL_BACK;
    frontFace: number = E.GL_CCW;
    polygonModeFront: number = E.GL_FILL;
    polygonModeBack: number = E.GL_FILL;
    shadeModel: number = E.GL_SMOOTH;
    fogHint: number = E.GL_DONT_CARE;
    readonly fog = new FogState();
    readonly lights: LightState[] = Array.from({ length: LIGHT_COUNT }, (_, i) => new LightState(i));
    readonly lightModelAmbient = vec4(0.2, 0.2, 0.2, 1);
    colorMaterialFace: number = E.GL_FRONT_AND_BACK;
    colorMaterialMode: number = E.GL_AMBIENT_AND_DIFFUSE;
    readonly materialFront = new MaterialState();
    readonly materialBack = new MaterialState();
    readonly currentColor = vec4(1, 1, 1, 1);
    readonly currentNormal = Float32Array.of(0, 0, 1);
    // Current raster position in window coordinates (x, y, z, w) and its valid bit.
    readonly rasterPos = vec4(0, 0, 0, 1);
    rasterPosValid = true;
    pixelZoomX = 1;
    pixelZoomY = 1;
    // glPixelTransferf colour scale and bias (RGBA), applied to framebuffer copies and reads.
    readonly pixelScale = vec4(1, 1, 1, 1);
    readonly pixelBias = vec4(0, 0, 0, 0);
    readonly genericArrays = Array.from({ length: 16 }, () => new ArrayPointer());
    genericArrayMask = 0;
    readonly vertexArray = new ArrayPointer();
    readonly normalArray = new ArrayPointer();
    readonly colorArray = new ArrayPointer();
    readonly texCoordArrays: ArrayPointer[];
    arrayBufferBinding = 0;
    elementArrayBufferBinding = 0;
    drawBuffer: number;
    readBuffer: number;
    // Pixel store, keyed by pname (UNPACK/PACK SWAP_BYTES, LSB_FIRST, ROW_LENGTH, SKIP_ROWS, SKIP_PIXELS, ALIGNMENT).
    readonly pixelStore = new Map<number, number>([
        [E.GL_UNPACK_SWAP_BYTES, 0],
        [E.GL_UNPACK_LSB_FIRST, 0],
        [E.GL_UNPACK_ROW_LENGTH, 0],
        [E.GL_UNPACK_SKIP_ROWS, 0],
        [E.GL_UNPACK_SKIP_PIXELS, 0],
        [E.GL_UNPACK_ALIGNMENT, 4],
        [E.GL_PACK_IMAGE_HEIGHT, 0],
        [E.GL_PACK_SKIP_IMAGES, 0],
        [E.GL_PACK_SWAP_BYTES, 0],
        [E.GL_PACK_LSB_FIRST, 0],
        [E.GL_PACK_ROW_LENGTH, 0],
        [E.GL_PACK_SKIP_ROWS, 0],
        [E.GL_PACK_SKIP_PIXELS, 0],
        [E.GL_PACK_ALIGNMENT, 4]
    ]);
    vertexProgramBinding = 0;
    pointSizeMin = 0;
    pointSizeMax = 1;
    readonly pointDistanceAttenuation = Float32Array.of(1, 0, 0);
    pointFadeThreshold = 1;
    readonly attribStack: AttribEntry[] = [];
    private readonly rectangleMatrix = identity();

    constructor(unitCount: number, doubleBuffered: boolean) {
        this.unitCount = unitCount;
        this.units = Array.from({ length: unitCount }, (_, index) => new TextureUnitState(index));
        this.texCoordArrays = Array.from({ length: unitCount }, () => new ArrayPointer());
        this.drawBuffer = this.readBuffer = doubleBuffered ? E.GL_BACK : E.GL_FRONT;
    }

    // Records a GL error: the first one sticks until read (glGetError semantics).
    setError(code: number): void {
        if (this.error === E.GL_NO_ERROR) {
            this.error = code;
        }
    }

    takeError(): number {
        const e = this.error;
        this.error = E.GL_NO_ERROR;
        return e;
    }

    // GL sets the viewport and scissor box to the window size when the context is first made current.
    initWindowRects(width: number, height: number): void {
        this.uniformRevision++;
        this.viewport.set([0, 0, width, height]);
        this.scissor.set([0, 0, width, height]);
    }

    // OpenGL 1.4 glBlendFuncSeparate, used to key WebGPU pipelines only for distinct alpha factors.
    get separateAlpha(): boolean {
        return this.blendSrcAlpha !== this.blendSrc || this.blendDstAlpha !== this.blendDst;
    }

    get unit(): TextureUnitState {
        return this.units[this.activeTexture];
    }

    // ----- enables -------------------------------------------------------------------------------------------

    // Sets an enable. Returns false (and records INVALID_ENUM) for a cap the mirror does not know.
    setEnabled(cap: number, on: boolean): boolean {
        const unit = this.unit;
        if (cap === E.GL_TEXTURE_1D || cap === E.GL_TEXTURE_2D || cap === E.GL_TEXTURE_3D || cap === E.GL_TEXTURE_CUBE_MAP) {
            unit.targetEnabled.set(cap, on);
            return true;
        }
        if (cap >= E.GL_TEXTURE_GEN_S && cap <= E.GL_TEXTURE_GEN_Q) {
            unit.genEnabled[cap - E.GL_TEXTURE_GEN_S] = on;
            return true;
        }
        const current = this.enabled.get(cap);
        if (current === undefined) {
            this.setError(E.GL_INVALID_ENUM);
            return false;
        }
        if (current === on) {
            return true;
        }
        if (cap === E.GL_COLOR_MATERIAL && on) {
            this.uniformRevision++;
        }
        this.enabled.set(cap, on);
        // GL: while COLOR_MATERIAL is enabled the tracked material parameters follow the current colour, starting
        // at the moment it is enabled.
        if (cap === E.GL_COLOR_MATERIAL && on) {
            this.trackColorMaterial();
        }
        return true;
    }

    // OpenGL 2.1 §4.1.3 applies alpha-to-coverage only when rendering to a multisample buffer.
    alphaToCoverageEnabled(samples: number): boolean {
        return samples > 1 && (this.enabled.mask & ServerFlag.AlphaToCoverage) !== 0 && this.isEnabled(E.GL_MULTISAMPLE);
    }

    isEnabled(cap: number): boolean {
        const server = this.enabled.get(cap);
        if (server !== undefined) {
            return server;
        }
        const unit = this.unit;
        if (isTextureTarget(cap)) {
            return (unit.targetEnabled.mask & (1 << textureTargetSlot(cap))) !== 0;
        }
        if (cap >= E.GL_TEXTURE_GEN_S && cap <= E.GL_TEXTURE_GEN_Q) {
            return unit.genEnabled[cap - E.GL_TEXTURE_GEN_S];
        }
        return false;
    }

    // The texture target a unit samples, by GL's priority (cube > 3D > 2D > 1D), or 0 when none is enabled. Whether the
    // bound object is complete is the texture table's business (an incomplete texture disables the unit).
    unitTarget(unit: number): TextureTarget | 0 {
        return this.units[unit].targetEnabled.selected;
    }

    // ----- current colour and colour material -----------------------------------------------------------------

    setCurrentColor(r: number, g: number, b: number, a: number): void {
        const c = this.currentColor;
        if (Object.is(c[0], r) && Object.is(c[1], g) && Object.is(c[2], b) && Object.is(c[3], a)) {
            return;
        }
        this.uniformRevision++;
        c[0] = r;
        c[1] = g;
        c[2] = b;
        c[3] = a;
        if ((this.enabled.mask & ServerFlag.ColorMaterial) !== 0) {
            this.trackColorMaterial();
        }
    }

    private trackColorMaterial(): void {
        if (this.colorMaterialFace !== E.GL_BACK) {
            this.applyCurrentColor(this.materialFront);
        }
        if (this.colorMaterialFace !== E.GL_FRONT) {
            this.applyCurrentColor(this.materialBack);
        }
    }

    private applyCurrentColor(material: MaterialState): void {
        const mode = this.colorMaterialMode;
        if (mode === E.GL_AMBIENT || mode === E.GL_AMBIENT_AND_DIFFUSE) {
            material.ambient.set(this.currentColor);
        }
        if (mode === E.GL_DIFFUSE || mode === E.GL_AMBIENT_AND_DIFFUSE) {
            material.diffuse.set(this.currentColor);
        }
        if (mode === E.GL_SPECULAR) {
            material.specular.set(this.currentColor);
        }
        if (mode === E.GL_EMISSION) {
            material.emission.set(this.currentColor);
        }
    }

    setColorMaterial(face: number, mode: number): void {
        if (this.colorMaterialFace === face && this.colorMaterialMode === mode) {
            return;
        }
        this.uniformRevision++;
        this.colorMaterialFace = face;
        this.colorMaterialMode = mode;
        if ((this.enabled.mask & ServerFlag.ColorMaterial) !== 0) {
            this.trackColorMaterial();
        }
    }

    // ----- matrices --------------------------------------------------------------------------------------------

    // The stack MatrixMode selects (TEXTURE: the active unit's stack).
    get currentStack(): Mat4[] {
        if (this.matrixMode === E.GL_PROJECTION) {
            return this.projectionStack;
        }
        if (this.matrixMode === E.GL_TEXTURE) {
            return this.unit.matrixStack;
        }
        return this.modelviewStack;
    }

    private get stackDepthLimit(): number {
        if (this.matrixMode === E.GL_PROJECTION) {
            return PROJECTION_STACK_DEPTH;
        }
        if (this.matrixMode === E.GL_TEXTURE) {
            return TEXTURE_STACK_DEPTH;
        }
        return MODELVIEW_STACK_DEPTH;
    }

    get current(): Mat4 {
        const s = this.currentStack;
        return s[s.length - 1];
    }

    get modelview(): Mat4 {
        return this.modelviewStack[this.modelviewStack.length - 1];
    }

    modelviewInverse(): Float64Array | null {
        const m = this.modelview;
        if (this.inverseVersion === this.modelviewVersion && m === this.lastModelviewMat) {
            return this.inverseModelview;
        }
        let words: Uint32Array | undefined;
        if (m === this.lastModelviewMat && this.lastModelviewWords !== null) {
            words = this.lastModelviewWords;
        } else {
            words = this.matrixWords.get(m);
            if (!words) {
                words = new Uint32Array(m.buffer, m.byteOffset, m.length);
                this.matrixWords.set(m, words);
            }
            this.lastModelviewMat = m;
            this.lastModelviewWords = words;
        }
        const src = this.inverseSource;
        let diff = this.inverseVersion === -1;
        if (!diff) {
            for (let i = 0; i < 16; i++) {
                if (src[i] !== words[i]) {
                    diff = true;
                    break;
                }
            }
        }
        if (diff) {
            src.set(words);
            this.inverseModelview = invert(m, (this.inverseWork ??= new Float64Array(16)));
        }
        this.inverseVersion = this.modelviewVersion;
        return this.inverseModelview;
    }

    get projection(): Mat4 {
        return this.projectionStack[this.projectionStack.length - 1];
    }

    textureMatrix(unit: number): Mat4 {
        const s = this.units[unit].matrixStack;
        return s[s.length - 1];
    }

    /** The rectangle texture (TextureObject.rectangle) fixed-function texturing samples on `unit`, or null. */
    rectangleTexture(unit: number): TextureObject | null {
        const u = this.units[unit];
        const slot = u.targetEnabled.selectedSlot;
        if (slot < 0) {
            return null;
        }
        const texture = u.boundObjects[slot];
        return texture !== null && texture.rectangle ? texture : null;
    }

    /**
     * Whether the modelview turns x into y: Direct3D's sprites drawn rotated (Sprite.drawAffineMasked's minimap and
     * compass) carry their rotation in the world matrix, where scaled and 1:1 ones only scale and translate.
     */
    modelviewRotated(): boolean {
        const m = this.modelview;
        const eps = 1e-6 * (Math.abs(m[0]) + Math.abs(m[5]));
        return Math.abs(m[1]) > eps || Math.abs(m[4]) > eps;
    }

    /**
     * Whether fixed-function texturing on `unit` samples a texture magnified with linear filtering: how the 647
     * toolkits draw a sprite rotated or scaled (the minimap, the compass, map scenery), where a sprite drawn 1:1 and
     * text sample nearest.
     */
    linearlyMagnified(unit: number): boolean {
        const u = this.units[unit];
        const slot = u.targetEnabled.selectedSlot;
        if (slot < 0) {
            return false;
        }
        const texture = u.boundObjects[slot];
        return texture !== null && texture.magFilter === E.GL_LINEAR;
    }

    /**
     * The texture matrix fixed-function vertex processing applies on `unit`: the client's, followed for a
     * rectangle texture by the scale from its texel coordinates to 0..1. Decided by the texture the unit samples
     * when it draws, not by the last one bound: a unit can hold a rectangle texture while it samples a cube map.
     * Programs read the client's matrix (textureMatrix).
     */
    fixedTextureMatrix(unit: number): Mat4 {
        const m = this.textureMatrix(unit);
        const image = this.rectangleTexture(unit)?.baseImage();
        if (image == null || image.width === 0 || image.height === 0) {
            return m;
        }
        const out = this.rectangleMatrix;
        for (let c = 0; c < 4; c++) {
            out[c * 4] = m[c * 4] / image.width;
            out[c * 4 + 1] = m[c * 4 + 1] / image.height;
            out[c * 4 + 2] = m[c * 4 + 2];
            out[c * 4 + 3] = m[c * 4 + 3];
        }
        return out;
    }

    setMatrixMode(mode: number): void {
        this.matrixMode = mode;
    }

    private matrixChanged(): void {
        if (this.matrixMode === E.GL_TEXTURE) {
            this.unit.textureMatrixIsIdentity = false;
            this.uniformRevision++;
        } else {
            this.transformRevision++;
            if (this.matrixMode === E.GL_MODELVIEW) {
                this.modelviewVersion++;
            } else if (this.matrixMode === E.GL_PROJECTION) {
                this.projectionVersion++;
            }
        }
    }

    loadIdentity(): void {
        if (this.matrixMode === E.GL_TEXTURE) {
            const u = this.unit;
            if (u.textureMatrixIsIdentity) {
                return;
            }
            const m = u.matrixStack[u.matrixStack.length - 1];
            m.fill(0);
            m[0] = m[5] = m[10] = m[15] = 1;
            u.textureMatrixIsIdentity = true;
            this.uniformRevision++;
            return;
        }
        const m = this.current;
        if (
            m[0] === 1 &&
            m[5] === 1 &&
            m[10] === 1 &&
            m[15] === 1 &&
            Object.is(m[1], 0) &&
            Object.is(m[2], 0) &&
            Object.is(m[3], 0) &&
            Object.is(m[4], 0) &&
            Object.is(m[6], 0) &&
            Object.is(m[7], 0) &&
            Object.is(m[8], 0) &&
            Object.is(m[9], 0) &&
            Object.is(m[11], 0) &&
            Object.is(m[12], 0) &&
            Object.is(m[13], 0) &&
            Object.is(m[14], 0)
        ) {
            return;
        }
        this.matrixChanged();
        m.fill(0);
        m[0] = m[5] = m[10] = m[15] = 1;
    }

    // m is copied as raw bits.
    loadMatrix(m: Float32Array, offset: number): void {
        if (!copyFloatBitsChanged(this.current, m, offset, 16)) {
            return;
        }
        this.matrixChanged();
    }

    multMatrix(m: ArrayLike<number>): void {
        this.matrixChanged();
        multiply(this.current, this.current, m, this.matrixProduct);
    }

    translate(x: number, y: number, z: number): void {
        this.matrixChanged();
        const m = this.current;
        x = Math.fround(x);
        y = Math.fround(y);
        z = Math.fround(z);
        if (!Number.isFinite(x + y + z) || !finiteMatrix(m)) {
            const t = identity();
            t[12] = x;
            t[13] = y;
            t[14] = z;
            this.multMatrix(t);
            return;
        }
        for (let row = 0; row < 4; row++) {
            const a = m[row],
                b = m[4 + row],
                c = m[8 + row],
                d = m[12 + row];
            // The original dot product starts at positive zero, including for unaffected columns.
            m[row] = 0 + a;
            m[4 + row] = 0 + b;
            m[8 + row] = 0 + c;
            m[12 + row] = 0 + a * x + b * y + c * z + d;
        }
    }

    scale(x: number, y: number, z: number): void {
        this.matrixChanged();
        const m = this.current;
        if (!Number.isFinite(x + y + z) || !finiteMatrix(m)) {
            const scale = new Float64Array(16);
            scale[0] = x;
            scale[5] = y;
            scale[10] = z;
            scale[15] = 1;
            this.multMatrix(scale);
            return;
        }
        for (let row = 0; row < 4; row++) {
            const a = m[row],
                b = m[4 + row],
                c = m[8 + row],
                d = m[12 + row];
            m[row] = 0 + a * x;
            m[4 + row] = 0 + b * y;
            m[8 + row] = 0 + c * z;
            m[12 + row] = 0 + d;
        }
    }

    // glRotate: angle in degrees about (x, y, z), normalised; a zero axis leaves the matrix unchanged.
    rotate(angle: number, x: number, y: number, z: number): void {
        this.matrixChanged();
        const m = this.current;
        // The camera rotates around +X and +Y. For finite inputs the zero terms
        // contribute nothing after the dot product's initial +0. The fixed axis
        // retains (1 - cos) + cos because it can round differently from 1.
        if (z === 0 && ((x === 1 && y === 0) || (x === 0 && y === 1)) && Number.isFinite(angle * Math.PI) && finiteMatrix(m)) {
            const xAxis = x === 1;
            const cached = xAxis ? this.xRotation : this.yRotation;
            let cos: number;
            let sin: number;
            if (angle === 180) {
                cos = -1;
                sin = Math.sin(Math.PI);
            } else {
                if (!Object.is(angle, cached.angle)) {
                    const rad = (angle * Math.PI) / 180;
                    cached.angle = angle;
                    cached.cos = Math.cos(rad);
                    cached.sin = Math.sin(rad);
                }
                cos = cached.cos;
                sin = cached.sin;
            }
            const diagonal = 1 - cos + cos;
            const rotated = xAxis ? 4 : 0;
            const fixed = xAxis ? 0 : 4;
            const s = xAxis ? sin : -sin;
            for (let row = 0; row < 4; row++) {
                const a = m[rotated + row],
                    b = m[8 + row];
                m[fixed + row] = 0 + m[fixed + row] * diagonal;
                m[rotated + row] = 0 + a * cos + b * s;
                m[8 + row] = 0 + a * -s + b * cos;
                m[12 + row] = 0 + m[12 + row];
            }
            return;
        }
        const len = Math.sqrt(x * x + y * y + z * z);
        if (len === 0) {
            return;
        }
        x /= len;
        y /= len;
        z /= len;
        const rad = (angle * Math.PI) / 180;
        const cos = Math.cos(rad),
            sin = Math.sin(rad),
            t = 1 - cos;
        const xx = x * x * t + cos,
            yx = y * x * t + z * sin,
            zx = x * z * t - y * sin;
        const xy = x * y * t - z * sin,
            yy = y * y * t + cos,
            zy = y * z * t + x * sin;
        const xz = x * z * t + y * sin,
            yz = y * z * t - x * sin,
            zz = z * z * t + cos;
        if (!Number.isFinite(x + y + z + cos) || !finiteMatrix(m)) {
            const rotation = Float64Array.of(xx, yx, zx, 0, xy, yy, zy, 0, xz, yz, zz, 0, 0, 0, 0, 1);
            this.multMatrix(rotation);
            return;
        }
        for (let row = 0; row < 4; row++) {
            const a = m[row],
                b = m[4 + row],
                c = m[8 + row],
                d = m[12 + row];
            m[row] = 0 + a * xx + b * yx + c * zx;
            m[4 + row] = 0 + a * xy + b * yy + c * zy;
            m[8 + row] = 0 + a * xz + b * yz + c * zz;
            m[12 + row] = 0 + d;
        }
    }

    ortho(l: number, r: number, b: number, t: number, n: number, f: number): void {
        if (l === r || b === t || n === f) {
            this.setError(E.GL_INVALID_VALUE);
            return;
        }
        const o = this.orthoWork;
        o[0] = 2 / (r - l);
        o[5] = 2 / (t - b);
        o[10] = -2 / (f - n);
        o[12] = -(r + l) / (r - l);
        o[13] = -(t + b) / (t - b);
        o[14] = -(f + n) / (f - n);
        o[15] = 1;
        this.multMatrix(o);
    }

    pushMatrix(): void {
        const s = this.currentStack;
        if (s.length >= this.stackDepthLimit) {
            this.setError(E.GL_STACK_OVERFLOW);
            return;
        }
        const next = this.freeMatrices.pop() ?? new Float32Array(16);
        next.set(s[s.length - 1]);
        s.push(next);
    }

    popMatrix(): void {
        this.matrixChanged();
        const s = this.currentStack;
        if (s.length <= 1) {
            this.setError(E.GL_STACK_UNDERFLOW);
            return;
        }
        this.freeMatrices.push(s[s.length - 1]);
        s.pop();
    }

    // ----- texgen and lights: transformed into eye space when specified -------------------------------------------

    // OBJECT_PLANE is stored as given. EYE_PLANE p is stored as p * M^-1, M the modelview current now (GL 2.1 2.12.3);
    // a singular modelview stores p unchanged (GL leaves the result undefined).
    setTexGenPlane(coord: number, pname: number, params: Float32Array, offset: number): void {
        this.uniformRevision++;
        const g = this.unit.gen[coord];
        if (pname === E.GL_OBJECT_PLANE) {
            copyFloatBits(g.objectPlane, params, offset, 4);
            return;
        }
        let p = params;
        if (offset !== 0 || params.length !== 4) {
            p = this.vectorWork ??= new Float32Array(4);
            copyFloatBits(p, params, offset, 4);
        }
        const inv = this.modelviewInverse();
        if (inv === null) {
            g.eyePlane.set(p);
            return;
        }
        // Read all four coefficients before writing. The supplied plane may alias the destination.
        const x = p[0],
            y = p[1],
            z = p[2],
            w = p[3];
        for (let j = 0; j < 4; j++) {
            g.eyePlane[j] = x * inv[j * 4] + y * inv[j * 4 + 1] + z * inv[j * 4 + 2] + w * inv[j * 4 + 3];
        }
    }

    // POSITION is transformed by the current modelview; AMBIENT and DIFFUSE are stored as given (light colours are
    // not clamped: LIGHT1's diffuse is negative).
    setLightVector(light: number, pname: number, params: Float32Array, offset: number): void {
        const l = this.lights[light];
        if (pname === E.GL_POSITION) {
            const p = (this.vectorWork ??= new Float32Array(4));
            copyFloatBits(p, params, offset, 4);
            const m = this.modelview;
            const px = p[0],
                py = p[1],
                pz = p[2],
                pw = p[3];
            const nx = Math.fround(m[0] * px + m[4] * py + m[8] * pz + m[12] * pw);
            const ny = Math.fround(m[1] * px + m[5] * py + m[9] * pz + m[13] * pw);
            const nz = Math.fround(m[2] * px + m[6] * py + m[10] * pz + m[14] * pw);
            const nw = Math.fround(m[3] * px + m[7] * py + m[11] * pz + m[15] * pw);
            const dst = l.position;
            if (Object.is(dst[0], nx) && Object.is(dst[1], ny) && Object.is(dst[2], nz) && Object.is(dst[3], nw) && nx === nx && ny === ny && nz === nz && nw === nw) {
                return;
            }
            dst[0] = nx;
            dst[1] = ny;
            dst[2] = nz;
            dst[3] = nw;
            this.uniformRevision++;
        } else if (pname === E.GL_AMBIENT) {
            if (copyFloatBitsChanged(l.ambient, params, offset, 4)) {
                this.uniformRevision++;
            }
        } else if (pname === E.GL_DIFFUSE) {
            if (copyFloatBitsChanged(l.diffuse, params, offset, 4)) {
                this.uniformRevision++;
            }
        } else if (pname === E.GL_SPECULAR) {
            if (copyFloatBitsChanged(l.specular, params, offset, 4)) {
                this.uniformRevision++;
            }
        }
    }

    setLightScalar(light: number, pname: number, value: number): void {
        if (value < 0) {
            this.setError(E.GL_INVALID_VALUE);
            return;
        }
        const l = this.lights[light];
        if (pname === E.GL_CONSTANT_ATTENUATION) {
            if (Object.is(l.constantAttenuation, value)) {
                return;
            }
            l.constantAttenuation = value;
        } else if (pname === E.GL_LINEAR_ATTENUATION) {
            if (Object.is(l.linearAttenuation, value)) {
                return;
            }
            l.linearAttenuation = value;
        } else if (pname === E.GL_QUADRATIC_ATTENUATION) {
            if (Object.is(l.quadraticAttenuation, value)) {
                return;
            }
            l.quadraticAttenuation = value;
        } else {
            return;
        }
        this.uniformRevision++;
    }

    // LIGHT_MODEL_AMBIENT is not clamped. Copied as raw bits: glGetFloatv reads it back bit for bit.
    setLightModelAmbient(params: Float32Array, offset: number): void {
        if (copyFloatBitsChanged(this.lightModelAmbient, params, offset, 4)) {
            this.uniformRevision++;
        }
    }

    // ----- fog ------------------------------------------------------------------------------------------------

    setFogScalar(pname: number, value: number): void {
        if (pname === E.GL_FOG_MODE) {
            if (this.fog.mode === value) {
                return;
            }
            this.fog.mode = value;
        } else if (pname === E.GL_FOG_DENSITY) {
            if (value < 0) {
                this.setError(E.GL_INVALID_VALUE);
                return;
            }
            if (Object.is(this.fog.density, value)) {
                return;
            }
            this.fog.density = value;
        } else if (pname === E.GL_FOG_START) {
            if (Object.is(this.fog.start, value)) {
                return;
            }
            this.fog.start = value;
        } else if (pname === E.GL_FOG_END) {
            if (Object.is(this.fog.end, value)) {
                return;
            }
            this.fog.end = value;
        } else {
            return;
        }
        this.uniformRevision++;
    }

    // FOG_COLOR is clamped to [0, 1] when specified.
    setFogColor(params: Float32Array, offset: number): void {
        if (offset < 0 || offset + 4 > params.length) {
            throw new RangeError('GL read 4 floats at ' + offset + ' of a float[' + params.length + ']');
        }
        const r = clamp01(params[offset]);
        const g = clamp01(params[offset + 1]);
        const b = clamp01(params[offset + 2]);
        const a = clamp01(params[offset + 3]);
        const c = this.fog.color;
        if (Object.is(c[0], r) && Object.is(c[1], g) && Object.is(c[2], b) && Object.is(c[3], a)) {
            return;
        }
        c[0] = r;
        c[1] = g;
        c[2] = b;
        c[3] = a;
        this.uniformRevision++;
    }

    // ----- texture environment ----------------------------------------------------------------------------------

    setTexEnvEnum(pname: number, value: number): void {
        const env = this.unit.env;
        switch (pname) {
            case E.GL_TEXTURE_ENV_MODE:
                if (env.mode === value) {
                    return;
                }
                env.mode = value;
                break;
            case E.GL_COMBINE_RGB:
                if (env.combineRgb === value) {
                    return;
                }
                env.combineRgb = value;
                break;
            case E.GL_COMBINE_ALPHA:
                if (env.combineAlpha === value) {
                    return;
                }
                env.combineAlpha = value;
                break;
            case E.GL_SOURCE0_RGB:
                if (env.sourceRgb[0] === value) {
                    return;
                }
                env.sourceRgb[0] = value;
                break;
            case E.GL_SOURCE1_RGB:
                if (env.sourceRgb[1] === value) {
                    return;
                }
                env.sourceRgb[1] = value;
                break;
            case E.GL_SOURCE2_RGB:
                if (env.sourceRgb[2] === value) {
                    return;
                }
                env.sourceRgb[2] = value;
                break;
            case E.GL_SOURCE0_ALPHA:
                if (env.sourceAlpha[0] === value) {
                    return;
                }
                env.sourceAlpha[0] = value;
                break;
            case E.GL_SOURCE1_ALPHA:
                if (env.sourceAlpha[1] === value) {
                    return;
                }
                env.sourceAlpha[1] = value;
                break;
            case E.GL_SOURCE2_ALPHA:
                if (env.sourceAlpha[2] === value) {
                    return;
                }
                env.sourceAlpha[2] = value;
                break;
            case E.GL_OPERAND0_RGB:
                if (env.operandRgb[0] === value) {
                    return;
                }
                env.operandRgb[0] = value;
                break;
            case E.GL_OPERAND1_RGB:
                if (env.operandRgb[1] === value) {
                    return;
                }
                env.operandRgb[1] = value;
                break;
            case E.GL_OPERAND2_RGB:
                if (env.operandRgb[2] === value) {
                    return;
                }
                env.operandRgb[2] = value;
                break;
            case E.GL_OPERAND0_ALPHA:
                if (env.operandAlpha[0] === value) {
                    return;
                }
                env.operandAlpha[0] = value;
                break;
            case E.GL_OPERAND1_ALPHA:
                if (env.operandAlpha[1] === value) {
                    return;
                }
                env.operandAlpha[1] = value;
                break;
            case E.GL_OPERAND2_ALPHA:
                if (env.operandAlpha[2] === value) {
                    return;
                }
                env.operandAlpha[2] = value;
                break;
            case E.GL_RGB_SCALE:
            case E.GL_ALPHA_SCALE:
                this.setTexEnvScale(pname, value);
                return;
            default:
                this.setError(E.GL_INVALID_ENUM);
                return;
        }
        env.invalidateShaderKey();
    }

    // RGB_SCALE and ALPHA_SCALE accept 1, 2 or 4.
    setTexEnvScale(pname: number, value: number): void {
        if (value !== 1 && value !== 2 && value !== 4) {
            this.setError(E.GL_INVALID_VALUE);
            return;
        }
        const env = this.unit.env;
        if (pname === E.GL_RGB_SCALE) {
            if (env.rgbScale === value) {
                return;
            }
            env.rgbScale = value;
        } else {
            if (env.alphaScale === value) {
                return;
            }
            env.alphaScale = value;
        }
        env.invalidateShaderKey();
    }

    // TEXTURE_ENV_COLOR is clamped to [0, 1] when specified.
    setTexEnvColor(params: Float32Array, offset: number): void {
        if (offset < 0 || offset + 4 > params.length) {
            throw new RangeError('GL read 4 floats at ' + offset + ' of a float[' + params.length + ']');
        }
        const r = clamp01(params[offset]);
        const g = clamp01(params[offset + 1]);
        const b = clamp01(params[offset + 2]);
        const a = clamp01(params[offset + 3]);
        const c = this.unit.env.color;
        if (Object.is(c[0], r) && Object.is(c[1], g) && Object.is(c[2], b) && Object.is(c[3], a)) {
            return;
        }
        c[0] = r;
        c[1] = g;
        c[2] = b;
        c[3] = a;
        this.uniformRevision++;
        this.unit.env.invalidateShaderKey(true);
    }

    // ----- raster position ----------------------------------------------------------------------------------------

    // glRasterPos: object (x, y, z, w) through the modelview and projection, clipped as a point, then to window
    // coordinates by the viewport and the depth range [0, 1]. A clipped point invalidates the raster position.
    setRasterPos(x: number, y: number, z: number, w: number): void {
        const input = this.rasterInput;
        input[0] = x;
        input[1] = y;
        input[2] = z;
        input[3] = w;
        const eye = transformPoint(this.modelview, input, this.rasterEye);
        const clip = transformPoint(this.projection, eye, this.rasterClip);
        const cw = clip[3];
        if (!(Math.abs(clip[0]) <= cw && Math.abs(clip[1]) <= cw && Math.abs(clip[2]) <= cw) || cw <= 0) {
            this.rasterPosValid = false;
            return;
        }
        const vp = this.viewport;
        this.rasterPos[0] = vp[0] + ((clip[0] / cw + 1) * vp[2]) / 2;
        this.rasterPos[1] = vp[1] + ((clip[1] / cw + 1) * vp[3]) / 2;
        this.rasterPos[2] = this.depthNear + (this.depthFar - this.depthNear) * (clip[2] / cw + 1) / 2;
        this.rasterPos[3] = cw;
        this.rasterPosValid = true;
    }

    // ----- attrib stack (ENABLE_BIT, FOG_BIT and VIEWPORT_BIT, the groups the jars push) ------------------------
    // VIEWPORT_BIT also holds the depth range, which is always [0, 1] here (no jar sets it).

    pushAttrib(mask: number): void {
        if (this.attribStack.length >= ATTRIB_STACK_DEPTH) {
            this.setError(E.GL_STACK_OVERFLOW);
            return;
        }
        let enables: EnableSnapshot | null = null;
        let fog: FogState | null = null;
        let fogEnabled: boolean | null = null;
        if ((mask & E.GL_ENABLE_BIT) !== 0) {
            enables = {
                server: new Map(this.enabled),
                units: this.units.map(u => ({ targets: new Map(u.targetEnabled), gen: [...u.genEnabled] }))
            };
        }
        if ((mask & E.GL_FOG_BIT) !== 0) {
            fog = new FogState();
            fog.copyFrom(this.fog);
            fogEnabled = this.enabled.get(E.GL_FOG) === true;
        }
        const viewport = (mask & E.GL_VIEWPORT_BIT) !== 0 ? this.viewport.slice() : null;
        this.attribStack.push({ mask, enables, fogEnabled, fog, viewport, depthNear: this.depthNear, depthFar: this.depthFar });
    }

    // Restores the groups the matching push saved. ENABLE_BIT before FOG_BIT, so a FOG_BIT push nested in the same
    // entry wins for FOG (both save the same value, so the order is not observable).
    popAttrib(): void {
        this.uniformRevision++;
        const entry = this.attribStack.pop();
        if (entry === undefined) {
            this.setError(E.GL_STACK_UNDERFLOW);
            return;
        }
        if (entry.enables !== null) {
            for (const [cap, on] of entry.enables.server) {
                this.enabled.set(cap, on);
            }
            entry.enables.units.forEach((saved, i) => {
                const u = this.units[i];
                for (const [t, on] of saved.targets) {
                    u.targetEnabled.set(t, on);
                }
                for (let k = 0; k < 4; k++) {
                    u.genEnabled[k] = saved.gen[k];
                }
            });
        }
        if (entry.fog !== null && entry.fogEnabled !== null) {
            this.fog.copyFrom(entry.fog);
            this.enabled.set(E.GL_FOG, entry.fogEnabled);
        }
        if (entry.viewport !== null) {
            this.viewport.set(entry.viewport);
            this.depthNear = entry.depthNear;
            this.depthFar = entry.depthFar;
        }
    }
}

// Copied by rs-lazarus from its std/src/natives/jagdx/Direct3DDevice.ts into the RuneScape 2 (rev
// 625) client (built 2010-10-18), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The native side of a jagdx.IDirect3DDevice: Direct3D 9 on the WebGPU GL driver (std/src/gpu).
//
// Direct3D's state goes to the driver's GL state: render states to enables, blending, depth and fog as
// they are set; texture stage states to GL_COMBINE texture environments, sampler states to the bound
// textures' parameters, and the vertex declaration with its streams to GL arrays, when a draw needs them.
// Matrices keep Direct3D's memory layout, which is GL's: WORLD x VIEW is the modelview, and lights, given
// in world space, go to GL under VIEW. The projection's clip z moves from Direct3D's [0, w] to GL's
// [-w, w], and the image half a pixel right and down: Direct3D 9 samples pixels at integer coordinates, GL
// half a pixel on (the client draws 2D half a pixel up and left for Direct3D). Vertex and pixel shaders run
// translated (gpu/dx/Direct3DShader.ts) in place of the fixed-function vertex stage and texture stages.

import type { WebGpuContext, WebGpuDrawable, WebGpuGL } from '../../gpu';
import { DIRECT3D_PIXEL_CONSTANT_BASE, DIRECT3D_PIXEL_CONSTANTS, DIRECT3D_VERTEX_CONSTANT_BASE, DIRECT3D_VERTEX_CONSTANTS, direct3DProgram, type Direct3DShader } from '../../gpu/dx/Direct3DShader';
import { PROGRAM_REGISTER_FLOATS, type TranslatedProgram } from '../../gpu/TranslatedProgram';
import { GLX as E } from '../../gpu/GlEnums';
import ByteBuffer from '../../java/nio/ByteBuffer';
import { GLContext } from '../../gpu/GlTypes';
import * as memory from '../memory';
import { addRef, createPeer, nativeOf, peerObject, release, type NativeObject } from '../peers';
import {
    SurfaceKind,
    D3D_OK,
    D3DERR_INVALIDCALL,
    D3DLOCK_DISCARD,
    D3DLOCK_READONLY,
    D3DUSAGE_DYNAMIC,
    E_FAIL,
    DeclarationResource,
    GeometryResource,
    LightStruct,
    type LockBufferStruct,
    type ShaderResource,
    SurfaceResource,
    TextureResource,
    TextureKind,
    lockTextureRegion,
    renderTargetFormat,
    surfaceRectFits,
    textureDescription,
    textureFormat,
    textureTransferBytes,
    unlockTextureRegion,
    updateTextureLevel,
    type VertexElement,
} from './resources';

// D3DRENDERSTATETYPE
const RS_ZENABLE = 7;
const RS_SHADEMODE = 9;
const RS_ZWRITEENABLE = 14;
const RS_ALPHATESTENABLE = 15;
const RS_SRCBLEND = 19;
const RS_DESTBLEND = 20;
const RS_CULLMODE = 22;
const RS_ZFUNC = 23;
const RS_ALPHAREF = 24;
const RS_ALPHAFUNC = 25;
const RS_ALPHABLENDENABLE = 27;
const RS_FOGENABLE = 28;
const RS_FOGCOLOR = 34;
const RS_FOGTABLEMODE = 35;
const RS_FOGSTART = 36;
const RS_FOGEND = 37;
const RS_FOGDENSITY = 38;
const RS_TEXTUREFACTOR = 60;
const RS_LIGHTING = 137;
const RS_AMBIENT = 139;
const RS_FOGVERTEXMODE = 140;
const RS_COLORVERTEX = 141;
const RS_DIFFUSEMATERIALSOURCE = 145;
const RS_AMBIENTMATERIALSOURCE = 147;
const RS_MULTISAMPLEANTIALIAS = 161;
const RS_COLORWRITEENABLE = 168;
const RS_SCISSORTESTENABLE = 174;

const FLOAT_STATES = new Set([RS_FOGSTART, RS_FOGEND, RS_FOGDENSITY]);

// Direct3D's defaults (with an automatic depth buffer), applied on creation and Reset.
const RENDER_STATE_DEFAULTS: readonly [number, number][] = [
    [RS_ZENABLE, 1],
    [RS_SHADEMODE, 2],
    [RS_ZWRITEENABLE, 1],
    [RS_ALPHATESTENABLE, 0],
    [RS_SRCBLEND, 2],
    [RS_DESTBLEND, 1],
    [RS_CULLMODE, 3],
    [RS_ZFUNC, 4],
    [RS_ALPHAREF, 0],
    [RS_ALPHAFUNC, 8],
    [RS_ALPHABLENDENABLE, 0],
    [RS_FOGENABLE, 0],
    [RS_FOGCOLOR, 0],
    [RS_FOGTABLEMODE, 0],
    [RS_FOGSTART, floatBits(0)],
    [RS_FOGEND, floatBits(1)],
    [RS_FOGDENSITY, floatBits(1)],
    [RS_TEXTUREFACTOR, -1],
    [RS_LIGHTING, 1],
    [RS_AMBIENT, 0],
    [RS_FOGVERTEXMODE, 0],
    [RS_COLORVERTEX, 1],
    [RS_DIFFUSEMATERIALSOURCE, 1],
    [RS_AMBIENTMATERIALSOURCE, 0],
    [RS_MULTISAMPLEANTIALIAS, 1],
    [RS_COLORWRITEENABLE, 15],
    [RS_SCISSORTESTENABLE, 0],
];

// D3DTEXTURESTAGESTATETYPE
const TSS_COLOROP = 1;
const TSS_COLORARG1 = 2;
const TSS_COLORARG2 = 3;
const TSS_ALPHAOP = 4;
const TSS_ALPHAARG1 = 5;
const TSS_ALPHAARG2 = 6;
const TSS_TEXCOORDINDEX = 11;
const TSS_TEXTURETRANSFORMFLAGS = 24;
const TSS_COLORARG0 = 26;
const TSS_ALPHAARG0 = 27;
const TSS_RESULTARG = 28;
const STAGE_STATES = 33;

// D3DTEXTUREOP
const TOP_DISABLE = 1;
const TOP_SELECTARG1 = 2;
const TOP_SELECTARG2 = 3;

// D3DTA
const TA_SELECTMASK = 0xf;
const TA_CURRENT = 1;
const TA_TFACTOR = 3;
const TA_COMPLEMENT = 0x10;
const TA_ALPHAREPLICATE = 0x20;

// D3DPRIMITIVETYPE
const PT_LINELIST = 2;
const PT_TRIANGLELIST = 4;
const PT_TRIANGLEFAN = 6;

/** The most vertices a solid draw (drawSolid) takes: the client's circles are fans of a few dozen. */
const SOLID_MAX_VERTICES = 256;

// D3DSAMPLERSTATETYPE
const SAMP_ADDRESSU = 1;
const SAMP_ADDRESSV = 2;
const SAMP_ADDRESSW = 3;
const SAMP_MAGFILTER = 5;
const SAMP_MINFILTER = 6;
const SAMP_MIPFILTER = 7;
const SAMPLER_STATES = 14;

// D3DDECLTYPE, D3DDECLUSAGE
const DECLTYPE_FLOAT1 = 0;
const DECLTYPE_FLOAT2 = 1;
const DECLTYPE_FLOAT4 = 3;
const DECLTYPE_D3DCOLOR = 4;
const DECLTYPE_UBYTE4N = 8;
const USAGE_POSITION = 0;
const USAGE_NORMAL = 3;
const USAGE_TEXCOORD = 5;
const USAGE_COLOR = 10;

// GL values the JOGL interface does not name.
const GL_BGRA = 0x80e1;
const GL_TEXTURE_CUBE_MAP = 0x8513;
const GL_TEXTURE_CUBE_MAP_POSITIVE_X = 0x8515;
const GL_TEXTURE_3D = 0x806f;
const GL_TEXTURE_WRAP_R = 0x8072;
const GL_NORMAL_MAP = 0x8511;
const GL_REFLECTION_MAP = 0x8512;
const GL_MULTISAMPLE = 0x809d;
const GL_STATIC_DRAW = 0x88e4;
const GL_STREAM_DRAW = 0x88e0;
const GL_UNPACK_ALIGNMENT = 0x0cf5;
const GL_PACK_ALIGNMENT = 0x0d05;

const BLEND_FACTORS = [-1, E.GL_ZERO, E.GL_ONE, E.GL_SRC_COLOR, E.GL_ONE_MINUS_SRC_COLOR, E.GL_SRC_ALPHA, E.GL_ONE_MINUS_SRC_ALPHA, E.GL_DST_ALPHA, E.GL_ONE_MINUS_DST_ALPHA, E.GL_DST_COLOR, E.GL_ONE_MINUS_DST_COLOR, E.GL_SRC_ALPHA_SATURATE];

const GEN_CAPS = [E.GL_TEXTURE_GEN_S, E.GL_TEXTURE_GEN_T, E.GL_TEXTURE_GEN_R];
const GEN_COORDS = [E.GL_S, E.GL_T, E.GL_R];
const EYE_PLANES = [new Float32Array([1, 0, 0, 0]), new Float32Array([0, 1, 0, 0]), new Float32Array([0, 0, 1, 0])];

function floatBits(value: number): number {
    return new Int32Array(new Float32Array([value]).buffer)[0];
}

function identity(): Float32Array {
    return new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
}

/** `out` = `a` x `b`, Direct3D matrices (row vectors: a's transform first). `out` is neither. */
function multiply(a: Float32Array | Float64Array, b: Float64Array, out: Float64Array): void {
    for (let r = 0; r < 16; r += 4) {
        const a0 = a[r],
            a1 = a[r + 1],
            a2 = a[r + 2],
            a3 = a[r + 3];
        out[r] = a0 * b[0] + a1 * b[4] + a2 * b[8] + a3 * b[12];
        out[r + 1] = a0 * b[1] + a1 * b[5] + a2 * b[9] + a3 * b[13];
        out[r + 2] = a0 * b[2] + a1 * b[6] + a2 * b[10] + a3 * b[14];
        out[r + 3] = a0 * b[3] + a1 * b[7] + a2 * b[11] + a3 * b[15];
    }
}

function glTarget(kind: TextureKind): number {
    return kind === TextureKind.Cube ? GL_TEXTURE_CUBE_MAP : kind === TextureKind.ThreeD ? GL_TEXTURE_3D : E.GL_TEXTURE_2D;
}

/** The components of a vertex element type the GL arrays can take, or 0. */
function elementComponents(type: number): number {
    if (type >= DECLTYPE_FLOAT1 && type <= DECLTYPE_FLOAT4) return type - DECLTYPE_FLOAT1 + 1;
    if (type === DECLTYPE_D3DCOLOR || type === DECLTYPE_UBYTE4N) return 4;
    return 0;
}

/** A D3DTA argument as a GL combiner source and operand. */
function combinerArgument(arg: number, alpha: boolean): [number, number] {
    const source = [E.GL_PRIMARY_COLOR, E.GL_PREVIOUS, E.GL_TEXTURE, E.GL_CONSTANT, E.GL_PRIMARY_COLOR, E.GL_PREVIOUS, E.GL_CONSTANT][arg & 0xf] ?? E.GL_PREVIOUS;
    const complement = (arg & 0x10) !== 0;
    const alphaReplicate = alpha || (arg & 0x20) !== 0;
    const operand = alphaReplicate ? (complement ? E.GL_ONE_MINUS_SRC_ALPHA : E.GL_SRC_ALPHA) : complement ? E.GL_ONE_MINUS_SRC_COLOR : E.GL_SRC_COLOR;
    return [source, operand];
}

/** A D3DTEXTUREOP and its arguments as a GL combine function: [mode, scale, ...source/operand pairs]. */
function combiner(op: number, arg1: number, arg2: number, arg0: number, alpha: boolean): number[] {
    const a1 = combinerArgument(arg1, alpha);
    const a2 = combinerArgument(arg2, alpha);
    const by = (source: number): [number, number] => [source, E.GL_SRC_ALPHA];
    switch (op) {
        case 2: // SELECTARG1
            return [E.GL_REPLACE, 1, ...a1];
        case 3: // SELECTARG2
            return [E.GL_REPLACE, 1, ...a2];
        case 4: // MODULATE
        case 5: // MODULATE2X
        case 6: // MODULATE4X
            return [E.GL_MODULATE, op === 4 ? 1 : op === 5 ? 2 : 4, ...a1, ...a2];
        case 7:
            return [E.GL_ADD, 1, ...a1, ...a2];
        case 8: // ADDSIGNED
        case 9: // ADDSIGNED2X
            return [E.GL_ADD_SIGNED, op === 8 ? 1 : 2, ...a1, ...a2];
        case 10:
            return [E.GL_SUBTRACT, 1, ...a1, ...a2];
        case 12: // BLENDDIFFUSEALPHA
            return [E.GL_INTERPOLATE, 1, ...a1, ...a2, ...by(E.GL_PRIMARY_COLOR)];
        case 13: // BLENDTEXTUREALPHA
            return [E.GL_INTERPOLATE, 1, ...a1, ...a2, ...by(E.GL_TEXTURE)];
        case 14: // BLENDFACTORALPHA
            return [E.GL_INTERPOLATE, 1, ...a1, ...a2, ...by(E.GL_CONSTANT)];
        case 16: // BLENDCURRENTALPHA
            return [E.GL_INTERPOLATE, 1, ...a1, ...a2, ...by(E.GL_PREVIOUS)];
        case 26: // LERP: arg0 * arg1 + (1 - arg0) * arg2
            return [E.GL_INTERPOLATE, 1, ...a1, ...a2, ...combinerArgument(arg0, alpha)];
        default:
            // Disabled alpha under an enabled colour stage passes the alpha on; the rest have no GL 1.x form.
            return op === TOP_DISABLE ? [E.GL_REPLACE, 1, E.GL_PREVIOUS, E.GL_SRC_ALPHA] : [E.GL_MODULATE, 1, ...a1, ...a2];
    }
}

interface Stream {
    buffer: GeometryResource | null;
    offset: number;
    stride: number;
}

let warned = new Set<string>();

function warnOnce(message: string): void {
    if (warned.size > 64) warned = new Set();
    if (warned.has(message)) return;
    warned.add(message);
    console.warn('[jagdx] ' + message);
}

// 742 names the device by its handle on every call. Drop the cached reference on disposal.
let lastHandle = 0n;
let lastDevice: Direct3DDevice | null = null;

/** The device behind a 647 jaclib peer or a 742 handle. */
export function device(self: object | bigint): Direct3DDevice {
    if (self === lastHandle && lastDevice !== null && lastDevice.gone !== true) return lastDevice;
    const value = nativeOf<Direct3DDevice>(self);
    if (value === null) throw new Error('IllegalStateException: jagdx device released');
    if (typeof self === 'bigint') {
        lastHandle = self;
        lastDevice = value;
    }
    return value;
}

export default class Direct3DDevice implements NativeObject {
    refs?: number;
    gone?: boolean;
    readonly gl: WebGpuGL;
    /** Texture stages the driver's indexed draws read. */
    readonly units: number;
    private disposed = false;
    private backBuffer = 0n;
    private windowDepth = 0n;
    private colorTarget = 0n;
    private depthTarget = 0n;

    private readonly renderStates = new Int32Array(256);
    private readonly renderFloats = new Float32Array(this.renderStates.buffer);
    private readonly stageStates = Array.from({ length: 8 }, () => new Int32Array(STAGE_STATES));
    private readonly samplerStates = Array.from({ length: 16 }, () => new Int32Array(SAMPLER_STATES));
    private readonly textures: (TextureResource | null)[] = new Array(16).fill(null);
    private readonly world = identity();
    private readonly view = identity();
    private readonly projection = identity();
    private readonly textureMatrices = Array.from({ length: 8 }, identity);
    private readonly textureMatrixVersions = new Int32Array(8);
    private readonly lights = new Map<number, LightStruct>();
    private readonly lightEnabled = new Uint8Array(8);
    private readonly viewport = { x: 0, y: 0, width: 1, height: 1 };
    private readonly scissor = { left: 0, top: 0, right: 1, bottom: 1 };
    private readonly streams: Stream[] = Array.from({ length: 16 }, () => ({ buffer: null, offset: 0, stride: 0 }));
    private indices: GeometryResource | null = null;
    private declaration: DeclarationResource | null = null;
    private fvfDeclaration: DeclarationResource | null = null;
    private vertexShader: ShaderResource | null = null;
    private pixelShader: ShaderResource | null = null;
    /** The half-pixel offset, then the vertex and pixel shader constants (Direct3DShader.ts). */
    private readonly registers = new Float32Array(PROGRAM_REGISTER_FLOATS);
    private readonly programs = new Map<string, TranslatedProgram>();

    // What needs telling the driver before the next draw.
    private viewportDirty = true;
    private projectionDirty = true;
    private modelviewDirty = true;
    private lightsDirty = true;
    private fogDirty = true;
    private lightingDirty = true;
    private arraysDirty = true;
    private stagesDirty = true;
    private appliedHeight = -1;

    // The driver's state as the device last set it.
    private activeUnit = 0;
    private readonly unitTarget = new Int32Array(8);
    private readonly unitTexture = new Int32Array(8).fill(-1);
    // Per unit, the stage states its combiners were set from (colour op and arguments 1, 2, 0, then alpha's),
    // and the texture transform flags, input size and matrix version its texture matrix was set from; valid
    // while the flag is 1. Compared as numbers: the stages are applied for most draws.
    private readonly unitCombiner = new Int32Array(8 * 8);
    private readonly unitCombinerValid = new Uint8Array(8);
    private readonly unitGen = new Int32Array(8).fill(-1);
    private readonly unitMatrix = new Int32Array(8 * 3);
    private readonly unitMatrixValid = new Uint8Array(8);
    private readonly texcoordSizes = new Int32Array(8);
    /** applyArrays: which units' texture coordinate arrays the declaration has. */
    private readonly texcoordArrays = new Uint8Array(8);
    /** Whether each render state's value in renderStates has been applied since the last reset. */
    private readonly renderStateApplied = new Uint8Array(256);
    private readonly dummies = new Map<TextureKind, TextureResource>();
    private readonly matrixScratch = new Float32Array(16);
    /** D3DRS_TEXTUREFACTOR changed since the units' GL_TEXTURE_ENV_COLOR were set (a fill sets it per rectangle). */
    private factorDirty = true;
    private readonly factorScratch = new Float32Array(4);

    // drawSolid: VIEW x the projection as applyProjection gives it to GL (valid while the flag is clear), the
    // transform to clip space, the vertices there and their colour, and the vertex bytes last read as floats.
    private readonly solidViewProjection = new Float64Array(16);
    private solidViewProjectionDirty = true;
    private readonly solidMatrix = new Float64Array(16);
    private readonly solidProjection = new Float64Array(16);
    private readonly solidClip = new Float64Array(SOLID_MAX_VERTICES * 4);
    private readonly solidColour = new Float32Array(4);
    private solidBytes: Uint8Array | null = null;
    private solidFloats: Float32Array | null = null;

    constructor(
        readonly drawable: WebGpuDrawable,
        readonly context: WebGpuContext,
        gl: WebGpuGL
    ) {
        this.gl = gl;
        this.units = Math.min(3, gl.state.unitCount);
        this.reset();
    }

    dispose(): void {
        if (this.disposed) {
            return;
        }
        if (lastDevice === this) {
            lastDevice = null;
        }
        this.releaseTargets();
        this.disposed = true;
        if (GLContext.getCurrent() === this.context) {
            this.context.release();
        }
        this.context.destroy();
        this.drawable.setRealized(false);
    }

    /** The GL window (the back buffer) in the client's pixels. */
    windowSize(): [number, number] {
        const surface = this.drawable.surface;
        return [surface.logicalWidth ? surface.logicalWidth() : surface.width(), surface.logicalHeight ? surface.logicalHeight() : surface.height()];
    }

    /**
     * WebGPU device loss is permanent. Present reports E_FAIL so 742 counts the failure toward
     * toolkit fallback. Its D3DERR_DEVICELOST branch retries Reset indefinitely. On resize, 742
     * checks TestCooperativeLevel and can skip a Reset whose failure would call System.exit.
     * On any failed Present, 647 needs DEVICENOTRESET to release its chain and count failed resets.
     */
    get lost(): boolean {
        const gpu = this.drawable.factory.device();
        return gpu === null || gpu.lost;
    }

    /** Makes the device's context current; false while its canvas has no size. */
    ensureCurrent(): boolean {
        if (this.disposed) {
            return false;
        }
        if (GLContext.getCurrent() === this.context) {
            return true;
        }
        try {
            return this.context.makeCurrent() !== GLContext.CONTEXT_NOT_CURRENT;
        } catch {
            return false;
        }
    }

    /** Direct3D's default state, as after CreateDevice or Reset. */
    reset(): void {
        const gl = this.gl;
        this.releaseTargets();
        this.renderStateApplied.fill(0);
        gl.glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
        gl.glPixelStorei(GL_PACK_ALIGNMENT, 1);
        gl.glLightModelfv(E.GL_LIGHT_MODEL_AMBIENT, new Float32Array(4), 0);
        for (const [state, value] of RENDER_STATE_DEFAULTS) {
            this.setRenderState(state, value);
        }
        for (let s = 0; s < 8; s++) {
            const st = this.stageStates[s];
            st.fill(0);
            st[TSS_COLOROP] = s === 0 ? 4 : TOP_DISABLE;
            st[TSS_ALPHAOP] = s === 0 ? TOP_SELECTARG1 : TOP_DISABLE;
            st[TSS_COLORARG1] = st[TSS_ALPHAARG1] = 2;
            st[TSS_COLORARG2] = st[TSS_ALPHAARG2] = 1;
            st[TSS_COLORARG0] = st[TSS_ALPHAARG0] = st[TSS_RESULTARG] = 1;
            st[TSS_TEXCOORDINDEX] = s;
        }
        for (const ss of this.samplerStates) {
            ss.fill(0);
            ss[SAMP_ADDRESSU] = ss[SAMP_ADDRESSV] = ss[SAMP_ADDRESSW] = 1;
            ss[SAMP_MAGFILTER] = ss[SAMP_MINFILTER] = 1;
        }
        this.textures.fill(null);
        for (const m of [this.world, this.view, this.projection, ...this.textureMatrices]) {
            m.set(identity());
        }
        this.textureMatrixVersions.fill(0);
        this.lights.clear();
        this.lightEnabled.fill(0);
        const [width, height] = this.windowSize();
        Object.assign(this.viewport, { x: 0, y: 0, width: Math.max(1, width), height: Math.max(1, height) });
        Object.assign(this.scissor, { left: 0, top: 0, right: width, bottom: height });
        for (const stream of this.streams) {
            Object.assign(stream, { buffer: null, offset: 0, stride: 0 });
        }
        this.indices = null;
        this.declaration = this.fvfDeclaration = null;
        this.vertexShader = this.pixelShader = null;
        this.registers.fill(0);
        this.unitCombinerValid.fill(0);
        this.unitMatrixValid.fill(0);
        this.unitGen.fill(-1);
        this.unitTexture.fill(-1);
        this.viewportDirty = this.projectionDirty = this.modelviewDirty = this.lightsDirty = true;
        this.fogDirty = this.lightingDirty = this.arraysDirty = this.stagesDirty = true;
        this.factorDirty = this.solidViewProjectionDirty = true;
        this.colorTarget = this.windowSurface(false);
        this.depthTarget = this.windowSurface(true);
    }

    // ---- render, stage and sampler states -------------------------------------------------------

    private enable(cap: number, on: boolean): void {
        if (on) {
            this.gl.glEnable(cap);
        } else {
            this.gl.glDisable(cap);
        }
    }

    setRenderState(state: number, value: number): number {
        if (state < 0 || state > 255) {
            return D3DERR_INVALIDCALL;
        }
        // The client sets some states for every draw (D3DRS_TEXTUREFACTOR on each unit, for one); an unchanged
        // one is already in the driver. A float state comes back with its unchanged integer to apply its float.
        if (this.renderStateApplied[state] === 1 && this.renderStates[state] === value && !FLOAT_STATES.has(state)) {
            return D3D_OK;
        }
        this.renderStates[state] = value;
        this.renderStateApplied[state] = 1;
        const gl = this.gl;
        const rs = this.renderStates;
        switch (state) {
            case RS_ZENABLE:
                this.enable(E.GL_DEPTH_TEST, value !== 0);
                break;
            case RS_SHADEMODE:
                gl.glShadeModel(value === 1 ? E.GL_FLAT : E.GL_SMOOTH);
                break;
            case RS_ZWRITEENABLE:
                gl.glDepthMask(value !== 0);
                break;
            case RS_ALPHATESTENABLE:
                this.enable(E.GL_ALPHA_TEST, value !== 0);
                break;
            case RS_SRCBLEND:
            case RS_DESTBLEND: {
                let src = rs[RS_SRCBLEND];
                let dst = rs[RS_DESTBLEND];
                if (src === 12) {
                    [src, dst] = [5, 6];
                } // BOTHSRCALPHA
                else if (src === 13) {
                    [src, dst] = [6, 5];
                } // BOTHINVSRCALPHA
                const s = BLEND_FACTORS[src] ?? -1;
                const d = BLEND_FACTORS[dst] ?? -1;
                if (s >= 0 && d >= 0) {
                    gl.glBlendFunc(s, d);
                }
                break;
            }
            case RS_CULLMODE:
                // Direct3D culls by winding on screen, as GL does with its default front face (CCW).
                this.enable(E.GL_CULL_FACE, value === 2 || value === 3);
                if (value === 2) {
                    gl.glCullFace(E.GL_BACK);
                } else if (value === 3) {
                    gl.glCullFace(E.GL_FRONT);
                }
                break;
            case RS_ZFUNC:
                if (value >= 1 && value <= 8) {
                    gl.glDepthFunc(E.GL_NEVER + value - 1);
                }
                break;
            case RS_ALPHAREF:
            case RS_ALPHAFUNC: {
                const func = rs[RS_ALPHAFUNC];
                if (func >= 1 && func <= 8) {
                    gl.glAlphaFunc(E.GL_NEVER + func - 1, (rs[RS_ALPHAREF] & 0xff) / 255);
                }
                break;
            }
            case RS_ALPHABLENDENABLE:
                this.enable(E.GL_BLEND, value !== 0);
                break;
            case RS_FOGENABLE:
            case RS_FOGTABLEMODE:
            case RS_FOGVERTEXMODE:
                this.fogDirty = true;
                break;
            case RS_FOGCOLOR:
                gl.glFogfv(E.GL_FOG_COLOR, argb(value), 0);
                break;
            case RS_FOGSTART:
                gl.glFogf(E.GL_FOG_START, this.renderFloats[state]);
                break;
            case RS_FOGEND:
                gl.glFogf(E.GL_FOG_END, this.renderFloats[state]);
                break;
            case RS_FOGDENSITY:
                gl.glFogf(E.GL_FOG_DENSITY, this.renderFloats[state]);
                break;
            case RS_TEXTUREFACTOR:
                // Set on the units by the next draw that reads them (applyTextureFactor): solid draws take it as is.
                this.factorDirty = true;
                break;
            case RS_LIGHTING:
            case RS_COLORVERTEX:
            case RS_DIFFUSEMATERIALSOURCE:
            case RS_AMBIENTMATERIALSOURCE:
                this.lightingDirty = true;
                break;
            case RS_AMBIENT:
                gl.glLightModelfv(E.GL_LIGHT_MODEL_AMBIENT, argb(value), 0);
                break;
            case RS_MULTISAMPLEANTIALIAS:
                this.enable(GL_MULTISAMPLE, value !== 0);
                break;
            case RS_COLORWRITEENABLE:
                gl.glColorMask((value & 1) !== 0, (value & 2) !== 0, (value & 4) !== 0, (value & 8) !== 0);
                break;
            case RS_SCISSORTESTENABLE:
                this.enable(E.GL_SCISSOR_TEST, value !== 0);
                break;
        }
        return D3D_OK;
    }

    setRenderStateFloat(state: number, value: number): number {
        if (state < 0 || state > 255) {
            return D3DERR_INVALIDCALL;
        }
        if (!FLOAT_STATES.has(state)) {
            return this.setRenderState(state, Math.trunc(value));
        }
        this.renderFloats[state] = value;
        return this.setRenderState(state, this.renderStates[state]);
    }

    setTextureStageState(stage: number, type: number, value: number): number {
        if (stage < 0 || stage >= 8 || type < 0 || type >= STAGE_STATES) {
            return D3DERR_INVALIDCALL;
        }
        if (this.stageStates[stage][type] !== value) {
            this.stageStates[stage][type] = value;
            this.stagesDirty = true;
        }
        return D3D_OK;
    }

    setSamplerState(sampler: number, type: number, value: number): number {
        if (sampler < 0 || sampler >= 16 || type < 0 || type >= SAMPLER_STATES) {
            return D3D_OK;
        } // vertex texture samplers
        if (this.samplerStates[sampler][type] !== value) {
            this.samplerStates[sampler][type] = value;
            this.stagesDirty = true;
        }
        return D3D_OK;
    }

    setTexture(stage: number, texture: TextureResource | null): number {
        if (stage < 0 || stage >= 16) {
            return D3D_OK;
        }
        if (this.textures[stage] !== texture) {
            this.textures[stage] = texture;
            this.stagesDirty = true;
        }
        return D3D_OK;
    }

    // ---- transforms, lights, viewport ----------------------------------------------------------

    setTransform(state: number, matrix: Float32Array): number {
        if (matrix.length < 16) {
            return D3DERR_INVALIDCALL;
        }
        // The client passes exactly 16 floats; a longer array is read through a view (one allocation).
        const values = matrix.length === 16 ? matrix : matrix.subarray(0, 16);
        if (state === 256) {
            this.world.set(values);
            this.modelviewDirty = true;
        } else if (state === 2) {
            this.view.set(values);
            this.modelviewDirty = this.lightsDirty = this.solidViewProjectionDirty = true;
        } else if (state === 3) {
            this.projection.set(values);
            this.projectionDirty = this.solidViewProjectionDirty = true;
        } else if (state >= 16 && state < 24) {
            this.textureMatrices[state - 16].set(values);
            this.textureMatrixVersions[state - 16]++;
            this.stagesDirty = true;
        }
        return D3D_OK;
    }

    setLight(index: number, light: LightStruct): number {
        if (index < 0) {
            return D3DERR_INVALIDCALL;
        }
        if (index >= 8) {
            return D3D_OK;
        }
        const copy = new LightStruct();
        copy.type = light.type;
        copy.diffuse.set(light.diffuse);
        copy.specular.set(light.specular);
        copy.ambient.set(light.ambient);
        copy.position.set(light.position);
        copy.direction.set(light.direction);
        copy.range = light.range;
        copy.falloff = light.falloff;
        copy.attenuation.set(light.attenuation);
        copy.theta = light.theta;
        copy.phi = light.phi;
        this.lights.set(index, copy);
        this.lightsDirty = true;
        return D3D_OK;
    }

    lightEnable(index: number, enabled: boolean): boolean {
        if (index < 0 || index >= 8) {
            return false;
        }
        this.lightEnabled[index] = enabled ? 1 : 0;
        this.lightsDirty = true;
        return true;
    }

    setViewport(x: number, y: number, width: number, height: number): number {
        Object.assign(this.viewport, { x, y, width: Math.max(1, width), height: Math.max(1, height) });
        // The projection's half-pixel offset is in viewport pixels.
        this.viewportDirty = this.solidViewProjectionDirty = true;
        return D3D_OK;
    }

    setScissorRect(left: number, top: number, right: number, bottom: number): number {
        Object.assign(this.scissor, { left, top, right, bottom });
        this.viewportDirty = true;
        return D3D_OK;
    }

    // ---- geometry and shaders ------------------------------------------------------------------

    setStreamSource(stream: number, buffer: GeometryResource | null, offset: number, stride: number): number {
        if (stream < 0 || stream >= 16) {
            return D3DERR_INVALIDCALL;
        }
        const s = this.streams[stream];
        // The client binds the same quad and line buffers before every 2D draw.
        if (s.buffer === buffer && s.offset === offset && s.stride === stride) {
            return D3D_OK;
        }
        s.buffer = buffer;
        s.offset = offset;
        s.stride = stride;
        this.arraysDirty = true;
        return D3D_OK;
    }

    setIndices(buffer: GeometryResource | null): number {
        this.indices = buffer;
        return D3D_OK;
    }

    setVertexDeclaration(declaration: DeclarationResource | null): number {
        // Arrays and texture coordinate sizes depend only on which declaration (its elements never change).
        if (this.declaration === declaration && this.fvfDeclaration === null) {
            return D3D_OK;
        }
        this.declaration = declaration;
        this.fvfDeclaration = null;
        this.arraysDirty = this.stagesDirty = true;
        return D3D_OK;
    }

    /** A flexible vertex format as the declaration it stands for. */
    setFVF(fvf: number): number {
        const elements: VertexElement[] = [];
        let offset = 0;
        const add = (type: number, usage: number, usageIndex: number, bytes: number) => {
            elements.push({ stream: 0, offset, type, method: 0, usage, usageIndex });
            offset += bytes;
        };
        if ((fvf & 0xe) === 0x2) {
            add(2, USAGE_POSITION, 0, 12);
        } else if ((fvf & 0xe) !== 0) {
            return D3DERR_INVALIDCALL;
        } // pre-transformed and blended positions
        if (fvf & 0x10) {
            add(2, USAGE_NORMAL, 0, 12);
        }
        if (fvf & 0x20) {
            offset += 4;
        } // point size
        if (fvf & 0x40) {
            add(DECLTYPE_D3DCOLOR, USAGE_COLOR, 0, 4);
        }
        if (fvf & 0x80) {
            add(DECLTYPE_D3DCOLOR, USAGE_COLOR, 1, 4);
        }
        const count = (fvf >>> 8) & 0xf;
        for (let i = 0; i < count; i++) {
            const size = [2, 3, 4, 1][(fvf >>> (16 + 2 * i)) & 3];
            add(size - 1, USAGE_TEXCOORD, i, size * 4);
        }
        this.fvfDeclaration = new DeclarationResource(elements);
        this.declaration = null;
        this.arraysDirty = this.stagesDirty = true;
        return D3D_OK;
    }

    setVertexShader(shader: ShaderResource | null): number {
        if (this.vertexShader !== shader) {
            this.vertexShader = shader;
            this.stagesDirty = this.fogDirty = true;
            this.unitMatrixValid.fill(0);
            this.unitGen.fill(-1);
        }
        return D3D_OK;
    }

    setPixelShader(shader: ShaderResource | null): number {
        if (this.pixelShader !== shader) {
            this.pixelShader = shader;
            this.stagesDirty = true;
            this.unitCombinerValid.fill(0);
        }
        return D3D_OK;
    }

    setShaderConstants(pixel: boolean, start: number, values: Float32Array, count: number): number {
        const limit = pixel ? DIRECT3D_PIXEL_CONSTANTS : DIRECT3D_VERTEX_CONSTANTS;
        if (start < 0 || count < 0 || start + count > limit) {
            return D3DERR_INVALIDCALL;
        }
        const floats = Math.min(count * 4, values.length);
        const base = pixel ? DIRECT3D_PIXEL_CONSTANT_BASE : DIRECT3D_VERTEX_CONSTANT_BASE;
        this.registers.set(values.subarray(0, floats), (base + start) * 4);
        this.gl.direct3DConstantsChanged();
        return D3D_OK;
    }

    // ---- drawing -------------------------------------------------------------------------------

    private activeTexture(unit: number): void {
        if (this.activeUnit !== unit) {
            this.gl.glActiveTexture(E.GL_TEXTURE0 + unit);
            this.activeUnit = unit;
        }
    }

    private applyViewport(): void {
        const height = peerObject<SurfaceResource>(this.colorTarget)?.height ?? this.windowSize()[1];
        if (!this.viewportDirty && height === this.appliedHeight) {
            return;
        }
        const gl = this.gl;
        const v = this.viewport;
        gl.glViewport(v.x, height - v.y - v.height, v.width, v.height);
        const sc = this.scissor;
        gl.glScissor(sc.left, height - sc.bottom, Math.max(0, sc.right - sc.left), Math.max(0, sc.bottom - sc.top));
        this.registers[0] = 1 / v.width;
        this.registers[1] = -1 / v.height;
        gl.direct3DConstantsChanged();
        this.viewportDirty = false;
        this.appliedHeight = height;
        this.projectionDirty = true;
    }

    private applyProjection(): void {
        const p = this.projection;
        const m = this.matrixScratch;
        const px = 1 / this.viewport.width;
        const py = -1 / this.viewport.height;
        for (let c = 0; c < 16; c += 4) {
            const w = p[c + 3];
            m[c] = p[c] + w * px;
            m[c + 1] = p[c + 1] + w * py;
            m[c + 2] = 2 * p[c + 2] - w;
            m[c + 3] = w;
        }
        const gl = this.gl;
        gl.glMatrixMode(E.GL_PROJECTION);
        gl.glLoadMatrixf(m, 0);
        gl.glMatrixMode(E.GL_MODELVIEW);
        this.projectionDirty = false;
    }

    private applyModelview(): void {
        const gl = this.gl;
        gl.glMatrixMode(E.GL_MODELVIEW);
        gl.glLoadMatrixf(this.view, 0);
        if (this.lightsDirty) {
            this.applyLights();
        }
        gl.glMultMatrixf(this.world, 0);
        this.modelviewDirty = false;
    }

    /** Lights are in world space: GL takes their positions under the current modelview, VIEW. */
    private applyLights(): void {
        const gl = this.gl;
        const position = new Float32Array(4);
        for (let i = 0; i < 8; i++) {
            const light = this.lights.get(i);
            const slot = E.GL_LIGHT0 + i;
            if (light === undefined || this.lightEnabled[i] === 0) {
                gl.glDisable(slot);
                continue;
            }
            gl.glEnable(slot);
            gl.glLightfv(slot, E.GL_AMBIENT, light.ambient, 0);
            gl.glLightfv(slot, E.GL_DIFFUSE, light.diffuse, 0);
            // Specular light needs D3DRS_SPECULARENABLE, which the device does not implement (nor the driver GL_SPECULAR).
            if (light.type === 3) {
                position.set([-light.direction[0], -light.direction[1], -light.direction[2], 0]);
                gl.glLightfv(slot, E.GL_POSITION, position, 0);
                gl.setPointLightRange(i, -1);
            } else {
                position.set([light.position[0], light.position[1], light.position[2], 1]);
                gl.glLightfv(slot, E.GL_POSITION, position, 0);
                gl.glLightf(slot, E.GL_CONSTANT_ATTENUATION, light.attenuation[0]);
                gl.glLightf(slot, E.GL_LINEAR_ATTENUATION, light.attenuation[1]);
                gl.glLightf(slot, E.GL_QUADRATIC_ATTENUATION, light.attenuation[2]);
                gl.setPointLightRange(i, light.range);
            }
        }
        this.lightsDirty = false;
    }

    private applyFog(): void {
        const rs = this.renderStates;
        const mode = rs[RS_FOGTABLEMODE] !== 0 ? rs[RS_FOGTABLEMODE] : rs[RS_FOGVERTEXMODE];
        const on = rs[RS_FOGENABLE] !== 0 && (this.vertexShader !== null || mode !== 0);
        this.enable(E.GL_FOG, on);
        if (on && mode !== 0) {
            this.gl.glFogi(E.GL_FOG_MODE, mode === 1 ? E.GL_EXP : mode === 2 ? E.GL_EXP2 : E.GL_LINEAR);
        }
        this.fogDirty = false;
    }

    private applyLighting(): void {
        const rs = this.renderStates;
        this.enable(E.GL_LIGHTING, rs[RS_LIGHTING] !== 0);
        // The client takes ambient and diffuse from the vertex colour; GL tracks both together.
        const tracked = rs[RS_COLORVERTEX] !== 0 && (rs[RS_DIFFUSEMATERIALSOURCE] === 1 || rs[RS_AMBIENTMATERIALSOURCE] === 1);
        if (tracked) {
            this.gl.glColorMaterial(E.GL_FRONT_AND_BACK, E.GL_AMBIENT_AND_DIFFUSE);
        }
        this.enable(E.GL_COLOR_MATERIAL, tracked);
        this.lightingDirty = false;
    }

    private applyArrays(): void {
        const gl = this.gl;
        const declaration = this.declaration ?? this.fvfDeclaration;
        let vertex = false;
        let color = false;
        let normal = false;
        const texcoords = this.texcoordArrays;
        texcoords.fill(0);
        this.texcoordSizes.fill(0);
        for (const e of declaration?.elements ?? []) {
            const stream = this.streams[e.stream];
            const components = elementComponents(e.type);
            if (stream === undefined || stream.buffer === null || components === 0) {
                continue;
            }
            const float = e.type <= DECLTYPE_FLOAT4;
            gl.glBindBufferARB(E.GL_ARRAY_BUFFER, stream.buffer.name);
            const offset = BigInt(stream.offset + e.offset);
            const stride = stream.stride;
            if (e.usage === USAGE_POSITION && e.usageIndex === 0 && float && components >= 2) {
                gl.glVertexPointer(components, E.GL_FLOAT, stride, offset);
                vertex = true;
            } else if (e.usage === USAGE_NORMAL && e.usageIndex === 0 && float && components === 3) {
                gl.glNormalPointer(E.GL_FLOAT, stride, offset);
                normal = true;
            } else if (e.usage === USAGE_COLOR && e.usageIndex === 0) {
                if (e.type === DECLTYPE_D3DCOLOR) {
                    gl.glColorPointer(GL_BGRA, E.GL_UNSIGNED_BYTE, stride, offset);
                } else if (e.type === DECLTYPE_UBYTE4N) {
                    gl.glColorPointer(4, E.GL_UNSIGNED_BYTE, stride, offset);
                } else if (float && components >= 3) {
                    gl.glColorPointer(components, E.GL_FLOAT, stride, offset);
                } else {
                    continue;
                }
                color = true;
            } else if (e.usage === USAGE_TEXCOORD && e.usageIndex < this.units && float) {
                gl.glClientActiveTexture(E.GL_TEXTURE0 + e.usageIndex);
                gl.glTexCoordPointer(components, E.GL_FLOAT, stride, offset);
                texcoords[e.usageIndex] = 1;
                this.texcoordSizes[e.usageIndex] = components;
            }
        }
        this.clientState(E.GL_VERTEX_ARRAY, vertex);
        this.clientState(E.GL_COLOR_ARRAY, color);
        this.clientState(E.GL_NORMAL_ARRAY, normal);
        for (let n = 0; n < this.units; n++) {
            gl.glClientActiveTexture(E.GL_TEXTURE0 + n);
            this.clientState(E.GL_TEXTURE_COORD_ARRAY, texcoords[n] === 1);
        }
        // Without a diffuse component Direct3D's vertices are white.
        if (!color) {
            gl.glColor4f(1, 1, 1, 1);
        }
        this.arraysDirty = false;
    }

    private clientState(array: number, on: boolean): void {
        if (on) {
            this.gl.glEnableClientState(array);
        } else {
            this.gl.glDisableClientState(array);
        }
    }

    /** A 1x1 white texture of a kind, for stages that sample without one. */
    private dummy(kind: TextureKind): TextureResource {
        let texture = this.dummies.get(kind);
        if (texture === undefined) {
            const created = this.createTexture(kind, 1, 1, 1, 1, 0, 21);
            if (created === null) {
                throw new Error('jagdx: no placeholder texture');
            }
            texture = created;
            const white = ByteBuffer.wrap(new Int8Array([-1, -1, -1, -1]));
            const target = glTarget(kind);
            this.bindForUpdate(texture);
            if (kind === TextureKind.ThreeD) {
                this.gl.glTexSubImage3D(target, 0, 0, 0, 0, 1, 1, 1, GL_BGRA, E.GL_UNSIGNED_BYTE, white);
            } else if (kind === TextureKind.Cube) {
                for (let f = 0; f < 6; f++) {
                    this.gl.glTexSubImage2D(GL_TEXTURE_CUBE_MAP_POSITIVE_X + f, 0, 0, 0, 1, 1, GL_BGRA, E.GL_UNSIGNED_BYTE, ByteBuffer.wrap(new Int8Array([-1, -1, -1, -1])));
                }
            } else {
                this.gl.glTexSubImage2D(target, 0, 0, 0, 1, 1, GL_BGRA, E.GL_UNSIGNED_BYTE, white);
            }
            this.dummies.set(kind, texture);
        }
        return texture;
    }

    /** Points texture unit `unit` (the active one) at a texture, or turns it off. */
    private bindUnit(unit: number, texture: TextureResource | null): void {
        const gl = this.gl;
        const target = texture === null ? 0 : glTarget(texture.kind);
        if (this.unitTarget[unit] !== target) {
            for (const t of [E.GL_TEXTURE_2D, GL_TEXTURE_3D, GL_TEXTURE_CUBE_MAP]) {
                this.enable(t, t === target);
            }
            this.unitTarget[unit] = target;
            this.unitTexture[unit] = -1;
        }
        if (texture !== null && this.unitTexture[unit] !== texture.name) {
            gl.glBindTexture(target, texture.name);
            this.unitTexture[unit] = texture.name;
        }
    }

    /** Binds a texture on the active unit to define or update it (the stages rebind before the next draw). */
    private bindForUpdate(texture: TextureResource): void {
        this.gl.glBindTexture(glTarget(texture.kind), texture.name);
        this.unitTexture[this.activeUnit] = -1;
        this.stagesDirty = true;
    }

    private applySampler(sampler: number, texture: TextureResource): void {
        const gl = this.gl;
        const ss = this.samplerStates[sampler];
        const target = glTarget(texture.kind);
        const wrap = (mode: number) => (mode === 3 || mode === 4 ? E.GL_CLAMP_TO_EDGE : E.GL_REPEAT);
        const s = wrap(ss[SAMP_ADDRESSU]);
        const t = wrap(ss[SAMP_ADDRESSV]);
        const r = wrap(ss[SAMP_ADDRESSW]);
        if (texture.wrapS !== s) {
            gl.glTexParameteri(target, E.GL_TEXTURE_WRAP_S, (texture.wrapS = s));
        }
        if (texture.wrapT !== t) {
            gl.glTexParameteri(target, E.GL_TEXTURE_WRAP_T, (texture.wrapT = t));
        }
        if (texture.kind !== TextureKind.TwoD && texture.wrapR !== r) {
            gl.glTexParameteri(target, GL_TEXTURE_WRAP_R, (texture.wrapR = r));
        }
        const mag = ss[SAMP_MAGFILTER] === 1 ? E.GL_NEAREST : E.GL_LINEAR;
        const nearest = ss[SAMP_MINFILTER] === 1;
        const mip = texture.mipmapped ? ss[SAMP_MIPFILTER] : 0;
        const min =
            mip === 0 ? (nearest ? E.GL_NEAREST : E.GL_LINEAR)
                : mip === 1 ? (nearest ? E.GL_NEAREST_MIPMAP_NEAREST : E.GL_LINEAR_MIPMAP_NEAREST)
                    : nearest ? E.GL_NEAREST_MIPMAP_LINEAR : E.GL_LINEAR_MIPMAP_LINEAR;
        if (texture.magFilter !== mag) {
            gl.glTexParameteri(target, E.GL_TEXTURE_MAG_FILTER, (texture.magFilter = mag));
        }
        if (texture.minFilter !== min) {
            gl.glTexParameteri(target, E.GL_TEXTURE_MIN_FILTER, (texture.minFilter = min));
        }
    }

    private applyCombiner(unit: number, st: Int32Array): void {
        const applied = this.unitCombiner;
        const at = unit * 8;
        const c0 = st[TSS_COLOROP], c1 = st[TSS_COLORARG1], c2 = st[TSS_COLORARG2], c3 = st[TSS_COLORARG0];
        const a0 = st[TSS_ALPHAOP], a1 = st[TSS_ALPHAARG1], a2 = st[TSS_ALPHAARG2], a3 = st[TSS_ALPHAARG0];
        if (
            this.unitCombinerValid[unit] === 1 &&
            applied[at] === c0 && applied[at + 1] === c1 && applied[at + 2] === c2 && applied[at + 3] === c3 &&
            applied[at + 4] === a0 && applied[at + 5] === a1 && applied[at + 6] === a2 && applied[at + 7] === a3
        ) {
            return;
        }
        applied[at] = c0;
        applied[at + 1] = c1;
        applied[at + 2] = c2;
        applied[at + 3] = c3;
        applied[at + 4] = a0;
        applied[at + 5] = a1;
        applied[at + 6] = a2;
        applied[at + 7] = a3;
        this.unitCombinerValid[unit] = 1;
        const rgb = combiner(c0, c1, c2, c3, false);
        const alpha = combiner(a0, a1, a2, a3, true);
        const gl = this.gl;
        gl.glTexEnvi(E.GL_TEXTURE_ENV, E.GL_TEXTURE_ENV_MODE, E.GL_COMBINE);
        const set = (fn: number[], mode: number, scale: number, source0: number, operand0: number) => {
            gl.glTexEnvi(E.GL_TEXTURE_ENV, mode, fn[0]);
            gl.glTexEnvf(E.GL_TEXTURE_ENV, scale, fn[1]);
            for (let i = 0; 2 + 2 * i < fn.length; i++) {
                gl.glTexEnvi(E.GL_TEXTURE_ENV, source0 + i, fn[2 + 2 * i]);
                gl.glTexEnvi(E.GL_TEXTURE_ENV, operand0 + i, fn[3 + 2 * i]);
            }
        };
        set(rgb, E.GL_COMBINE_RGB, E.GL_RGB_SCALE, E.GL_SOURCE0_RGB, E.GL_OPERAND0_RGB);
        set(alpha, E.GL_COMBINE_ALPHA, E.GL_ALPHA_SCALE, E.GL_SOURCE0_ALPHA, E.GL_OPERAND0_ALPHA);
    }

    /** D3DTSS_TCI_CAMERASPACE* texture coordinate generation on the active unit. */
    private applyTexgen(unit: number, mode: number): void {
        if (this.unitGen[unit] === mode) {
            return;
        }
        this.unitGen[unit] = mode;
        const gl = this.gl;
        if (mode === 2) {
            // Camera space position: eye-linear planes given under an identity modelview.
            gl.glMatrixMode(E.GL_MODELVIEW);
            gl.glPushMatrix();
            gl.glLoadIdentity();
            for (let c = 0; c < 3; c++) {
                gl.glTexGeni(GEN_COORDS[c], E.GL_TEXTURE_GEN_MODE, E.GL_EYE_LINEAR);
                gl.glTexGenfv(GEN_COORDS[c], E.GL_EYE_PLANE, EYE_PLANES[c], 0);
            }
            gl.glPopMatrix();
        } else if (mode === 1 || mode === 3) {
            for (let c = 0; c < 3; c++) {
                gl.glTexGeni(GEN_COORDS[c], E.GL_TEXTURE_GEN_MODE, mode === 1 ? GL_NORMAL_MAP : GL_REFLECTION_MAP);
            }
        }
        for (let c = 0; c < 3; c++) {
            this.enable(GEN_CAPS[c], mode >= 1 && mode <= 3);
        }
    }

    /**
     * D3DTSS_TEXTURETRANSFORMFLAGS on the active unit. Direct3D pads a 2-component coordinate to
     * (u, v, 1, 0) where GL has (s, t, 0, 1), so the third matrix row moves to the fourth; outside
     * projected mode the result's last component is 1.
     */
    private applyTextureMatrix(unit: number, st: Int32Array): void {
        const flags = st[TSS_TEXTURETRANSFORMFLAGS];
        const tci = st[TSS_TEXCOORDINDEX];
        const inputs = tci >>> 16 !== 0 ? 3 : this.texcoordSizes[tci & 7] || 2;
        const version = this.textureMatrixVersions[unit];
        const applied = this.unitMatrix;
        const at = unit * 3;
        if (this.unitMatrixValid[unit] === 1 && applied[at] === flags && applied[at + 1] === inputs && applied[at + 2] === version) {
            return;
        }
        applied[at] = flags;
        applied[at + 1] = inputs;
        applied[at + 2] = version;
        this.unitMatrixValid[unit] = 1;
        const gl = this.gl;
        const count = flags & 0xff;
        const projected = (flags & 0x100) !== 0;
        gl.glMatrixMode(E.GL_TEXTURE);
        if (count === 0 && !projected) {
            gl.glLoadIdentity();
        } else {
            const m = this.matrixScratch;
            m.set(this.textureMatrices[unit]);
            if (inputs === 1 || inputs === 2) {
                for (let c = 0; c < 4; c++) {
                    m[12 + c] = m[4 * inputs + c];
                    m[4 * inputs + c] = 0;
                }
            }
            if (!projected) {
                m[3] = m[7] = m[11] = 0;
                m[15] = 1;
            } else if (count >= 1 && count <= 3) {
                for (let r = 0; r < 16; r += 4) {
                    m[r + 3] = m[r + count - 1];
                }
            }
            gl.glLoadMatrixf(m, 0);
        }
        gl.glMatrixMode(E.GL_MODELVIEW);
    }

    private applyStages(): void {
        const vs = this.vertexShader?.shader ?? null;
        const ps = vs !== null ? (this.pixelShader?.shader ?? null) : null;
        let disabled = false;
        for (let unit = 0; unit < this.units; unit++) {
            const st = this.stageStates[unit];
            let texture: TextureResource | null = null;
            if (ps !== null) {
                // A pixel shader samples its samplers' textures whatever the stage states say.
                const dimension = ps.samplers.get(unit);
                if (dimension !== undefined) {
                    const kind: TextureKind = dimension;
                    texture = this.textures[unit];
                    if (texture === null || texture.kind !== kind) {
                        texture = this.dummy(kind);
                    }
                }
            } else if (!disabled && st[TSS_COLOROP] !== TOP_DISABLE) {
                texture = this.textures[unit] ?? this.dummy(TextureKind.TwoD);
            } else {
                disabled = true;
            }
            this.activeTexture(unit);
            this.bindUnit(unit, texture);
            if (texture === null) {
                continue;
            }
            this.applySampler(unit, texture);
            if (ps === null) {
                this.applyCombiner(unit, st);
            }
            const tci = st[TSS_TEXCOORDINDEX];
            this.gl.setTextureCoordinateIndex(unit, Math.min(tci & 0xffff, vs !== null ? 7 : this.units - 1));
            if (vs === null) {
                this.applyTexgen(unit, tci >>> 16);
                this.applyTextureMatrix(unit, st);
            }
        }
        this.stagesDirty = false;
    }

    private program(vs: Direct3DShader, ps: Direct3DShader | null): TranslatedProgram {
        const key = vs.id + ':' + (ps?.id ?? 0);
        let program = this.programs.get(key);
        if (program === undefined) {
            program = direct3DProgram(vs, ps, this.registers);
            this.programs.set(key, program);
        }
        return program;
    }

    /** Brings the driver up to the device's state; false when nothing can draw now. */
    private prepareDraw(): boolean {
        if (!this.ensureCurrent()) {
            return false;
        }
        this.applyViewport();
        const vs = this.vertexShader;
        if (vs !== null) {
            this.gl.setDirect3DProgram(this.program(vs.shader, this.pixelShader?.shader ?? null));
        } else {
            this.gl.setDirect3DProgram(null);
            if (this.projectionDirty) {
                this.applyProjection();
            }
            if (this.modelviewDirty || this.lightsDirty) {
                this.applyModelview();
            }
        }
        if (this.fogDirty) {
            this.applyFog();
        }
        if (this.lightingDirty) {
            this.applyLighting();
        }
        if (this.arraysDirty) {
            this.applyArrays();
            this.stagesDirty = true;
        }
        if (this.factorDirty) {
            this.applyTextureFactor();
        }
        if (this.stagesDirty) {
            this.applyStages();
        }
        return true;
    }

    /** D3DRS_TEXTUREFACTOR as each unit's GL_TEXTURE_ENV_COLOR. */
    private applyTextureFactor(): void {
        const value = this.renderStates[RS_TEXTUREFACTOR];
        const color = this.factorScratch;
        color[0] = ((value >>> 16) & 0xff) / 255;
        color[1] = ((value >>> 8) & 0xff) / 255;
        color[2] = (value & 0xff) / 255;
        color[3] = (value >>> 24) / 255;
        for (let s = 0; s < this.units; s++) {
            this.activeTexture(s);
            this.gl.glTexEnvfv(E.GL_TEXTURE_ENV, E.GL_TEXTURE_ENV_COLOR, color, 0);
        }
        this.factorDirty = false;
    }

    /**
     * The colour the texture stages give every pixel when stage 0 selects the texture factor for both colour and
     * alpha and the stages after it are off (the client's flat 2D state: fillRect, drawLine), into solidColour; false
     * for any other stage setup. Fog and the vertex stage must not apply either: no vertex shader, fog off.
     */
    private solidStages(): boolean {
        if (this.vertexShader !== null) {
            return false;
        }
        const rs = this.renderStates;
        const fogMode = rs[RS_FOGTABLEMODE] !== 0 ? rs[RS_FOGTABLEMODE] : rs[RS_FOGVERTEXMODE];
        if (rs[RS_FOGENABLE] !== 0 && fogMode !== 0) {
            return false;
        }
        const st = this.stageStates[0];
        if (st[TSS_RESULTARG] !== TA_CURRENT || this.stageStates[1][TSS_COLOROP] !== TOP_DISABLE) {
            return false;
        }
        const colorOp = st[TSS_COLOROP];
        const alphaOp = st[TSS_ALPHAOP];
        const color = colorOp === TOP_SELECTARG1 ? st[TSS_COLORARG1] : colorOp === TOP_SELECTARG2 ? st[TSS_COLORARG2] : -1;
        const alpha = alphaOp === TOP_SELECTARG1 ? st[TSS_ALPHAARG1] : alphaOp === TOP_SELECTARG2 ? st[TSS_ALPHAARG2] : -1;
        if (color < 0 || alpha < 0 || (color & TA_SELECTMASK) !== TA_TFACTOR || (alpha & TA_SELECTMASK) !== TA_TFACTOR) {
            return false;
        }
        // As GL's combiner reads the constant: the operand's alpha replicate and complement (an alpha argument is alpha).
        const factor = rs[RS_TEXTUREFACTOR];
        const a = (factor >>> 24) / 255;
        const out = this.solidColour;
        if ((color & TA_ALPHAREPLICATE) !== 0) {
            out[0] = out[1] = out[2] = a;
        } else {
            out[0] = ((factor >>> 16) & 0xff) / 255;
            out[1] = ((factor >>> 8) & 0xff) / 255;
            out[2] = (factor & 0xff) / 255;
        }
        if ((color & TA_COMPLEMENT) !== 0) {
            out[0] = 1 - out[0];
            out[1] = 1 - out[1];
            out[2] = 1 - out[2];
        }
        out[3] = (alpha & TA_COMPLEMENT) !== 0 ? 1 - a : a;
        return true;
    }

    /** solidViewProjection: VIEW x the projection as applyProjection gives it to GL, clip z and half pixel included. */
    private updateSolidViewProjection(): void {
        const p = this.projection;
        const q = this.solidProjection;
        const px = 1 / this.viewport.width;
        const py = -1 / this.viewport.height;
        for (let r = 0; r < 16; r += 4) {
            const w = p[r + 3];
            q[r] = p[r] + w * px;
            q[r + 1] = p[r + 1] + w * py;
            q[r + 2] = 2 * p[r + 2] - w;
            q[r + 3] = w;
        }
        multiply(this.view, q, this.solidViewProjection);
        this.solidViewProjectionDirty = false;
    }

    /**
     * A draw that colours every pixel with the texture factor (solidStages), as fills and lines without the arrays:
     * the stream's positions go to clip space here (WORLD x VIEW x projection, as GL would take them) and the factor
     * becomes each vertex's colour. The driver's immediate renderer then joins successive fills into one draw, where
     * through the arrays each takes a draw of its own, with the world matrix and the factor as uniforms: the world
     * map draws every tile so. False when the draw is not one of these; then nothing has been done.
     */
    private drawSolid(type: number, first: number, primitives: number): boolean {
        const mode = type === PT_TRIANGLEFAN ? E.GL_TRIANGLE_FAN : type === PT_TRIANGLELIST ? E.GL_TRIANGLES : type === PT_LINELIST ? E.GL_LINES : -1;
        if (mode < 0) {
            return false;
        }
        const count = type === PT_TRIANGLEFAN ? primitives + 2 : type === PT_TRIANGLELIST ? primitives * 3 : primitives * 2;
        if (count > SOLID_MAX_VERTICES || !this.solidStages()) {
            return false;
        }
        // The positions: a float element of stream data the CPU holds, at 4-byte alignment.
        const declaration = this.declaration ?? this.fvfDeclaration;
        if (declaration === null) {
            return false;
        }
        let position: VertexElement | null = null;
        for (const e of declaration.elements) {
            if (e.usage === USAGE_POSITION && e.usageIndex === 0) {
                position = e;
                break;
            }
        }
        if (position === null || position.type < DECLTYPE_FLOAT2 || position.type > DECLTYPE_FLOAT4) {
            return false;
        }
        const stream = this.streams[position.stream];
        if (stream === undefined || stream.buffer === null) {
            return false;
        }
        const bytes = this.gl.bufferBytes(stream.buffer.name);
        if (bytes === null) {
            return false;
        }
        if (bytes !== this.solidBytes) {
            this.solidBytes = bytes;
            this.solidFloats = (bytes.byteOffset & 3) === 0 ? new Float32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength >> 2) : null;
        }
        const floats = this.solidFloats;
        const components = position.type - DECLTYPE_FLOAT1 + 1;
        const base = stream.offset + position.offset + first * stream.stride;
        if (floats === null || first < 0 || (base & 3) !== 0 || (stream.stride & 3) !== 0 || base + (count - 1) * stream.stride + components * 4 > bytes.byteLength) {
            return false;
        }
        if (!this.ensureCurrent()) {
            return true;
        }
        this.applyViewport();
        if (this.solidViewProjectionDirty) {
            this.updateSolidViewProjection();
        }
        const m = this.solidMatrix;
        multiply(this.world, this.solidViewProjection, m);
        const clip = this.solidClip;
        const step = stream.stride >> 2;
        for (let i = 0, at = base >> 2; i < count; i++, at += step) {
            const x = floats[at];
            const y = floats[at + 1];
            const z = components >= 3 ? floats[at + 2] : 0;
            const w = components === 4 ? floats[at + 3] : 1;
            const o = i * 4;
            clip[o] = x * m[0] + y * m[4] + z * m[8] + w * m[12];
            clip[o + 1] = x * m[1] + y * m[5] + z * m[9] + w * m[13];
            clip[o + 2] = x * m[2] + y * m[6] + z * m[10] + w * m[14];
            clip[o + 3] = x * m[3] + y * m[7] + z * m[11] + w * m[15];
        }
        try {
            this.gl.drawDirect3DSolid(mode, clip, count, this.solidColour);
        } catch (e) {
            warnOnce('DrawPrimitive: ' + (e instanceof Error ? e.message : String(e)));
        }
        return true;
    }

    private draw(what: string, run: () => void): number {
        try {
            if (this.prepareDraw()) {
                run();
            }
        } catch (e) {
            warnOnce(what + ': ' + (e instanceof Error ? e.message : String(e)));
        }
        return D3D_OK;
    }

    drawPrimitive(type: number, first: number, primitives: number): number {
        if (type < 1 || type > 6 || first < 0 || primitives < 0) {
            return D3DERR_INVALIDCALL;
        }
        if (primitives > 0 && this.drawSolid(type, first, primitives)) {
            return D3D_OK;
        }
        const mode = [0, E.GL_POINTS, E.GL_LINES, E.GL_LINE_STRIP, E.GL_TRIANGLES, E.GL_TRIANGLE_STRIP, E.GL_TRIANGLE_FAN][type];
        const count = type === 1 ? primitives : type === 2 ? primitives * 2 : type === 3 ? primitives + 1 : type === 4 ? primitives * 3 : primitives + 2;
        return this.draw('DrawPrimitive', () => this.gl.glDrawArrays(mode, first, count));
    }

    /** IDirect3DDevice9::DrawIndexedPrimitive and 742 jagdx.IDirect3DDevice.DrawIndexedPrimitiveIB. */
    drawIndexedPrimitive(type: number, baseVertex: number, firstIndex: number, primitives: number, indices = this.indices): number {
        if (type < 1 || type > 6 || firstIndex < 0 || primitives < 0 || indices === null) {
            return D3DERR_INVALIDCALL;
        }
        return this.draw('DrawIndexedPrimitive', () => {
            this.gl.glBindBufferARB(E.GL_ELEMENT_ARRAY_BUFFER, indices.name);
            this.gl.drawDirect3DIndices(type, baseVertex, firstIndex, primitives, indices.indexBytes);
        });
    }

    /** Clears the viewport (within the scissor rectangle when that test is on). */
    clear(flags: number, color: number, z: number): number {
        if (!this.ensureCurrent()) {
            return D3D_OK;
        }
        this.applyViewport();
        const gl = this.gl;
        const height = peerObject<SurfaceResource>(this.colorTarget)?.height ?? this.windowSize()[1];
        const v = this.viewport;
        let left = v.x;
        let top = v.y;
        let right = v.x + v.width;
        let bottom = v.y + v.height;
        const scissored = this.renderStates[RS_SCISSORTESTENABLE] !== 0;
        if (scissored) {
            const sc = this.scissor;
            left = Math.max(left, sc.left);
            top = Math.max(top, sc.top);
            right = Math.min(right, sc.right);
            bottom = Math.min(bottom, sc.bottom);
        }
        if (right <= left || bottom <= top) {
            return D3D_OK;
        }
        let mask = 0;
        if (flags & 1) {
            const c = argb(color);
            gl.glClearColor(c[0], c[1], c[2], c[3]);
            mask |= E.GL_COLOR_BUFFER_BIT;
        }
        if (flags & 2) {
            gl.glClearDepth(z);
            gl.glDepthMask(true);
            mask |= E.GL_DEPTH_BUFFER_BIT;
        }
        if (mask === 0) {
            return D3D_OK;
        }
        gl.glEnable(E.GL_SCISSOR_TEST);
        gl.glScissor(left, height - bottom, right - left, bottom - top);
        try {
            gl.glClear(mask);
        } catch (e) {
            warnOnce('Clear: ' + (e instanceof Error ? e.message : String(e)));
        }
        gl.glDepthMask(this.renderStates[RS_ZWRITEENABLE] !== 0);
        this.enable(E.GL_SCISSOR_TEST, scissored);
        this.viewportDirty = true;
        return D3D_OK;
    }

    present(): number {
        if (this.lost) {
            return E_FAIL;
        }
        if (!this.ensureCurrent()) {
            return D3DERR_INVALIDCALL;
        }
        this.drawable.swapBuffers();
        return D3D_OK;
    }

    // ---- resources -------------------------------------------------------------------------------

    createBuffer(length: number, usage: number, indexBytes: number): GeometryResource | null {
        if (length <= 0) {
            return null;
        }
        const gl = this.gl;
        const ids = new Int32Array(1);
        gl.glGenBuffersARB(1, ids, 0);
        const target = indexBytes !== 0 ? E.GL_ELEMENT_ARRAY_BUFFER : E.GL_ARRAY_BUFFER;
        gl.glBindBufferARB(target, ids[0]);
        gl.glBufferDataARBBytes(target, length, null, 0, usage & D3DUSAGE_DYNAMIC ? GL_STREAM_DRAW : GL_STATIC_DRAW);
        const buffer = new GeometryResource(this, ids[0], length, indexBytes);
        buffer.dynamic = (usage & D3DUSAGE_DYNAMIC) !== 0;
        return buffer;
    }

    deleteBuffer(buffer: GeometryResource): void {
        if (this.disposed) {
            return;
        }
        for (const stream of this.streams) {
            if (stream.buffer === buffer) {
                stream.buffer = null;
            }
        }
        if (this.indices === buffer) {
            this.indices = null;
        }
        this.gl.glDeleteBuffersARB(1, new Int32Array([buffer.name]), 0);
        this.arraysDirty = true;
    }

    /** IDirect3D{Vertex,Index}Buffer::Lock: native memory holding the range, uploaded by unlockBuffer. */
    lockBuffer(buffer: GeometryResource, offset: number, length: number, flags: number, out: LockBufferStruct): number {
        if (buffer.lock !== null) {
            return D3DERR_INVALIDCALL;
        }
        if (length === 0 && offset === 0) {
            length = buffer.size;
        }
        if (offset < 0 || length <= 0 || offset + length > buffer.size) {
            return D3DERR_INVALIDCALL;
        }
        let address: bigint;
        if (buffer.dynamic) {
            buffer.lockBlock ??= memory.allocate(buffer.size);
            address = buffer.lockBlock;
        } else {
            address = memory.allocate(length);
        }
        if ((flags & D3DLOCK_DISCARD) === 0) {
            const bytes = this.gl.bufferBytes(buffer.name);
            if (bytes !== null && offset < bytes.length) {
                memory.write(address, 0, bytes, offset, Math.min(length, bytes.length - offset));
            }
        }
        buffer.lock = { address, offset, length, readOnly: (flags & D3DLOCK_READONLY) !== 0 };
        out.set(address, length);
        return D3D_OK;
    }

    unlockBuffer(buffer: GeometryResource): number {
        const lock = buffer.lock;
        if (lock === null) {
            return D3DERR_INVALIDCALL;
        }
        buffer.lock = null;
        if (!lock.readOnly) {
            this.updateBuffer(buffer, lock.offset, lock.address, lock.length);
        }
        if (!buffer.dynamic) {
            memory.free(lock.address);
        }
        return D3D_OK;
    }

    /** Copies `length` bytes of native memory at `address` into the buffer at `offset`. */
    updateBuffer(buffer: GeometryResource, offset: number, address: bigint, length: number): boolean {
        if (offset < 0 || length < 0 || offset + length > buffer.size) {
            return false;
        }
        if (length > 0) {
            this.updateBufferBytes(buffer, offset, memory.view(address, length));
        }
        return true;
    }

    /** jagdx vertex and index buffer uploads copy the caller's bytes into the GL buffer before returning. */
    updateBufferBytes(buffer: GeometryResource, offset: number, bytes: Uint8Array): void {
        const target = buffer.indexBytes !== 0 ? E.GL_ELEMENT_ARRAY_BUFFER : E.GL_ARRAY_BUFFER;
        this.gl.glBindBufferARB(target, buffer.name);
        this.gl.glBufferSubDataARBBytes(target, offset, bytes.length, bytes, 0);
    }

    /** IDirect3DDevice9::CreateTexture, CreateCubeTexture and CreateVolumeTexture. */
    createTexture(kind: TextureKind, width: number, height: number, depth: number, levels: number, usage: number, d3dFormat: number, pool = 0): TextureResource | null {
        const description = textureDescription(kind, width, height, depth, levels, usage, d3dFormat, pool);
        if (!description) {
            return null;
        }
        const { format, autoMipmap, levels: count } = description;
        const gl = this.gl;
        const ids = new Int32Array(1);
        gl.glGenTextures(1, ids, 0);
        const texture = new TextureResource(this, ids[0], kind, format, width, height, depth, count, autoMipmap, pool);
        this.bindForUpdate(texture);
        for (let level = 0; level < count; level++) {
            const w = Math.max(1, width >> level);
            const h = Math.max(1, height >> level);
            const d = Math.max(1, depth >> level);
            if (kind === TextureKind.ThreeD) {
                gl.glTexImage3D(GL_TEXTURE_3D, level, format.internal, w, h, d, 0, format.format, E.GL_UNSIGNED_BYTE, null);
            } else if (kind === TextureKind.Cube) {
                for (let f = 0; f < 6; f++) {
                    gl.glTexImage2D(GL_TEXTURE_CUBE_MAP_POSITIVE_X + f, level, format.internal, w, h, 0, format.format, E.GL_UNSIGNED_BYTE, null);
                }
            } else {
                gl.glTexImage2D(E.GL_TEXTURE_2D, level, format.internal, w, h, 0, format.format, E.GL_UNSIGNED_BYTE, null);
            }
        }
        return texture;
    }

    deleteTexture(texture: TextureResource): void {
        if (this.disposed) {
            return;
        }
        for (let i = 0; i < this.textures.length; i++) {
            if (this.textures[i] === texture) {
                this.textures[i] = null;
            }
        }
        this.gl.glDeleteTextures(1, new Int32Array([texture.name]), 0);
        for (let u = 0; u < this.unitTexture.length; u++) {
            if (this.unitTexture[u] === texture.name) {
                this.unitTexture[u] = -1;
            }
        }
        this.stagesDirty = true;
    }

    /** 742 jagdx Upload/Download copies rows between a D3DLOCKED_RECT or D3DLOCKED_BOX and a direct buffer. */
    transferTexture(texture: TextureResource, upload: boolean, face: number, level: number, x: number, y: number, z: number,
        width: number, height: number, depth: number, pitch: number, address: bigint): number {
        const size = textureTransferBytes(texture, face, level, x, y, z, width, height, depth, pitch);
        if (size < 0 || !memory.owns(Number(address), size)) {
            return D3DERR_INVALIDCALL;
        }
        const w = Math.max(1, texture.width >> level), h = Math.max(1, texture.height >> level), d = Math.max(1, texture.depth >> level);
        const bpp = texture.format.bytes, row = width * bpp;
        if (!pitch) {
            pitch = row;
        }
        const bytes = memory.view(address, size);
        this.bindForUpdate(texture);
        const target = texture.kind === TextureKind.Cube ? GL_TEXTURE_CUBE_MAP_POSITIVE_X + face : glTarget(texture.kind);
        const format = texture.format.format;
        const type = texture.format.type ?? E.GL_UNSIGNED_BYTE;
        if (upload) {
            let packed = bytes;
            if (pitch !== row) {
                packed = new Uint8Array(row * height * depth);
                for (let i = 0; i < height * depth; i++) {
                    packed.set(bytes.subarray(i * pitch, i * pitch + row), i * row);
                }
            }
            const pixels = ByteBuffer.wrap(packed);
            if (texture.kind === TextureKind.ThreeD) {
                this.gl.glTexSubImage3D(target, level, x, y, z, width, height, depth, format, type, pixels);
            } else {
                this.gl.glTexSubImage2D(target, level, x, y, width, height, format, type, pixels);
            }
            if (texture.autoMipmap && level === 0) {
                this.gl.glGenerateMipmapEXT(glTarget(texture.kind));
                texture.mipmapped = true;
                texture.minFilter = -1;
            }
        } else if (x === 0 && y === 0 && z === 0 && width === w && height === h && depth === d && pitch === row) {
            this.gl.glGetTexImage(target, level, format, type, bytes);
        } else {
            const full = new Uint8Array(w * h * d * bpp);
            this.gl.glGetTexImage(target, level, format, type, full);
            for (let slice = 0; slice < depth; slice++) {
                for (let line = 0; line < height; line++) {
                    const start = (((z + slice) * h + y + line) * w + x) * bpp;
                    bytes.set(full.subarray(start, start + row), (slice * height + line) * pitch);
                }
            }
        }
        return D3D_OK;
    }

    /** IDirect3DDevice9::UpdateTexture copies matching mip levels from D3DPOOL_SYSTEMMEM to D3DPOOL_DEFAULT. */
    updateTexture(source: TextureResource, dest: TextureResource): number {
        const first = updateTextureLevel(source, dest);
        if (source.device !== this || dest.device !== this || first < 0) {
            return D3DERR_INVALIDCALL;
        }
        const scratch = memory.allocate(dest.width * dest.height * dest.depth * dest.format.bytes);
        try {
            for (let face = 0; face < (dest.kind === TextureKind.Cube ? 6 : 1); face++) {
                for (let level = 0; level < dest.levels; level++) {
                    const w = Math.max(1, dest.width >> level), h = Math.max(1, dest.height >> level), d = Math.max(1, dest.depth >> level);
                    const read = this.transferTexture(source, false, face, first + level, 0, 0, 0, w, h, d, 0, scratch);
                    if (read !== D3D_OK) {
                        return read;
                    }
                    const write = this.transferTexture(dest, true, face, level, 0, 0, 0, w, h, d, 0, scratch);
                    if (write !== D3D_OK) {
                        return write;
                    }
                }
            }
            return D3D_OK;
        } finally {
            memory.free(scratch);
        }
    }

    /** IDirect3DDevice9::GetBackBuffer and GetDepthStencilSurface return referenced swap-chain surfaces. */
    windowSurface(depth: boolean): bigint {
        let h = depth ? this.windowDepth : this.backBuffer;
        if (!h) {
            const [w, height] = this.windowSize();
            h = createPeer(new SurfaceResource(depth ? SurfaceKind.Depth : SurfaceKind.Window, w, height, this));
            if (depth) {
                this.windowDepth = h;
            } else {
                this.backBuffer = h;
            }
        }
        addRef(h);
        return h;
    }

    /** IDirect3DDevice9::GetRenderTarget/GetDepthStencilSurface return the surface currently bound. */
    getSurface(depth: boolean): bigint {
        const h = depth ? this.depthTarget : this.colorTarget;
        if (h) {
            addRef(h);
        }
        return h;
    }

    /** IDirect3DDevice9::Reset and Destroy drop device-owned references to the old swap chain and targets. */
    private releaseTargets(): void {
        for (const h of [this.colorTarget, this.depthTarget, this.backBuffer, this.windowDepth]) {
            if (h) {
                release(h);
            }
        }
        this.colorTarget = this.depthTarget = this.backBuffer = this.windowDepth = 0n;
        this.gl.glBindFramebufferEXT(E.GL_FRAMEBUFFER_EXT, 0);
    }

    /** IDirect3DDevice9::CreateRenderTarget/CreateDepthStencilSurface allocate a color or depth renderbuffer. */
    createSurface(depth: boolean, w: number, h: number, format: number, samples: number): bigint {
        if (w <= 0 || h <= 0 || (!depth && !renderTargetFormat(format))) {
            return 0n;
        }
        const internal = depth ? (format === 80 ? E.GL_DEPTH_COMPONENT16 : E.GL_DEPTH_COMPONENT24) : textureFormat(format)?.internal;
        if (!internal) {
            return 0n;
        }
        const ids = new Int32Array(1);
        this.gl.glGenRenderbuffersEXT(1, ids, 0);
        this.gl.glBindRenderbufferEXT(E.GL_RENDERBUFFER_EXT, ids[0]);
        this.gl.glRenderbufferStorageMultisampleEXT(E.GL_RENDERBUFFER_EXT, samples, internal, w, h);
        const surface = new SurfaceResource(depth ? SurfaceKind.Depth : SurfaceKind.Target, w, h, this, 0n, 0, format);
        surface.renderbuffer = ids[0];
        return createPeer(surface);
    }

    /** IDirect3DTexture9::GetSurfaceLevel keeps the parent texture alive until the surface is released. */
    surfaceLevel(textureHandle: bigint, level: number): bigint {
        const tex = peerObject<TextureResource>(textureHandle);
        if (!tex || level < 0 || level >= tex.levels) {
            return 0n;
        }
        addRef(textureHandle);
        return createPeer(new SurfaceResource(SurfaceKind.Target, Math.max(1, tex.width >> level), Math.max(1, tex.height >> level), this, textureHandle, level, tex.format.d3d));
    }

    /** IDirect3DSurface9::Release tears down the backing framebuffer, renderbuffer and parent reference. */
    deleteSurface(surface: SurfaceResource): void {
        if (!this.disposed) {
            if (surface.framebuffer) {
                this.gl.glDeleteFramebuffersEXT(1, Int32Array.of(surface.framebuffer), 0);
            }
            if (surface.renderbuffer) {
                this.gl.glDeleteRenderbuffersEXT(1, Int32Array.of(surface.renderbuffer), 0);
            }
        }
        if (surface.textureHandle) {
            release(surface.textureHandle);
        }
    }

    /** Direct3D color targets are top-down, both in the swap chain and in renderable texture levels. */
    private bindSurface(target: number, surface: SurfaceResource | null): void {
        const gl = this.gl;
        if (!surface || surface.kind === SurfaceKind.Window) {
            gl.glBindFramebufferEXT(target, 0);
            return;
        }
        if (!surface.framebuffer) {
            surface.framebuffer = gl.createDirect3DFramebuffer();
            gl.glBindFramebufferEXT(target, surface.framebuffer);
            const texture = peerObject<TextureResource>(surface.textureHandle);
            if (texture) {
                gl.glFramebufferTexture2DEXT(target, E.GL_COLOR_ATTACHMENT0_EXT, E.GL_TEXTURE_2D, texture.name, surface.level);
            } else {
                gl.glFramebufferRenderbufferEXT(target, E.GL_COLOR_ATTACHMENT0_EXT, E.GL_RENDERBUFFER_EXT, surface.renderbuffer);
            }
        } else {
            gl.glBindFramebufferEXT(target, surface.framebuffer);
        }
    }

    /** IDirect3DDevice9::SetRenderTarget/SetDepthStencilSurface take a reference while the target is bound. */
    setSurface(depth: boolean, handle: bigint): number {
        const surface = peerObject<SurfaceResource>(handle);
        if (surface?.device && surface.device !== this) {
            return D3DERR_INVALIDCALL;
        }
        if (depth ? handle !== 0n && surface?.kind !== SurfaceKind.Depth : surface?.kind !== SurfaceKind.Target && surface?.kind !== SurfaceKind.Window) {
            return D3DERR_INVALIDCALL;
        }
        const previous = depth ? this.depthTarget : this.colorTarget;
        if (handle !== previous) {
            if (handle) {
                addRef(handle);
            }
            if (depth) {
                this.depthTarget = handle;
            } else {
                this.colorTarget = handle;
            }
            if (previous) {
                release(previous);
            }
        }
        const color = peerObject<SurfaceResource>(this.colorTarget);
        this.bindSurface(E.GL_FRAMEBUFFER_EXT, color);
        if (color?.kind === SurfaceKind.Target) {
            const z = peerObject<SurfaceResource>(this.depthTarget);
            this.gl.glFramebufferRenderbufferEXT(E.GL_FRAMEBUFFER_EXT, E.GL_DEPTH_ATTACHMENT_EXT, E.GL_RENDERBUFFER_EXT, z?.renderbuffer ?? 0);
        }
        if (!depth && surface) {
            this.setViewport(0, 0, surface.width, surface.height);
        }
        this.viewportDirty = true;
        return D3D_OK;
    }

    /** Lock{Rect,Box}: tightly packed native memory for the region, uploaded by unlockTexture. */
    lockTexture(texture: TextureResource, face: number, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, flags: number, out: LockBufferStruct): number {
        return lockTextureRegion(texture, texture.locks, face, level, x, y, z, width, height, depth, flags, out);
    }

    /** jagdx.UnlockRect/UnlockBox commits the previously locked face or volume region. */
    unlockTexture(texture: TextureResource, face: number, level: number): boolean {
        return unlockTextureRegion(texture.locks, face, level, lock =>
            this.transferTexture(texture, true, face, level, lock.x, lock.y, lock.z, lock.width, lock.height, lock.depth, 0, lock.address));
    }

    /** 742 IDirect3DSurface.Upload/Download on a lockable render target or D3DPOOL_SYSTEMMEM surface. */
    transferSurface(surface: SurfaceResource, upload: boolean, x: number, y: number, w: number, h: number, pitch: number, address: bigint): number {
        if (surface.kind === SurfaceKind.Depth || !surfaceRectFits(surface, x, y, w, h)) {
            return D3DERR_INVALIDCALL;
        }
        const tex = peerObject<TextureResource>(surface.textureHandle);
        if (tex) {
            return this.transferTexture(tex, upload, 0, surface.level, x, y, 0, w, h, 1, pitch, address);
        }
        if (surface.format !== 21 && surface.format !== 22) {
            return D3DERR_INVALIDCALL;
        }
        const row = w * 4;
        if (!pitch) {
            pitch = row;
        }
        const size = (h - 1) * pitch + row;
        if (pitch < row || !memory.owns(Number(address), size)) {
            return D3DERR_INVALIDCALL;
        }
        if (surface.kind === SurfaceKind.Memory) {
            const base = surface.address();
            const external = memory.view(address, size);
            for (let line = 0; line < h; line++) {
                const pixels = memory.view(base + BigInt(((y + line) * surface.width + x) * 4), row);
                if (upload) {
                    pixels.set(external.subarray(line * pitch, line * pitch + row));
                } else {
                    external.set(pixels, line * pitch);
                }
            }
            return D3D_OK;
        }
        if (upload) {
            const staging = this.createTexture(TextureKind.TwoD, w, h, 1, 1, 0, surface.format);
            if (!staging) {
                return D3DERR_INVALIDCALL;
            }
            const handle = createPeer(staging), level = this.surfaceLevel(handle, 0);
            try {
                const result = this.transferTexture(staging, true, 0, 0, 0, 0, 0, w, h, 1, pitch, address);
                return result !== D3D_OK ? result : this.stretchRect(peerObject<SurfaceResource>(level)!, 0, 0, w, h, surface, x, y, w, h);
            } finally {
                release(level);
                release(handle);
            }
        }
        const pixels = new Uint8Array(row * h);
        this.bindSurface(E.GL_READ_FRAMEBUFFER_EXT, surface);
        try {
            this.gl.glReadPixels(x, surface.height - y - h, w, h, GL_BGRA, E.GL_UNSIGNED_BYTE, ByteBuffer.wrap(pixels));
        } finally {
            this.bindSurface(E.GL_READ_FRAMEBUFFER_EXT, peerObject<SurfaceResource>(this.colorTarget));
        }
        for (let line = 0; line < h; line++) {
            memory.write(address, line * pitch, pixels, (h - line - 1) * row, row);
        }
        return D3D_OK;
    }

    /** IDirect3DDevice9::StretchRect and GetRenderTargetData, including MSAA resolves and texture-level destinations. */
    stretchRect(src: SurfaceResource, sx: number, sy: number, sw: number, sh: number, dst: SurfaceResource, dx: number, dy: number, dw: number, dh: number, filter = 1): number {
        if (!surfaceRectFits(src, sx, sy, sw, sh) || !surfaceRectFits(dst, dx, dy, dw, dh) || src.kind === SurfaceKind.Depth || dst.kind === SurfaceKind.Depth) {
            return D3DERR_INVALIDCALL;
        }
        if (!this.ensureCurrent()) {
            return D3DERR_INVALIDCALL;
        }
        if (dst.kind === SurfaceKind.Memory || src.kind === SurfaceKind.Memory) {
            if (sw !== dw || sh !== dh) {
                return D3DERR_INVALIDCALL;
            }
            if (dst.kind === SurfaceKind.Memory) {
                return this.transferSurface(src, false, sx, sy, sw, sh, dst.width * 4, dst.address() + BigInt((dy * dst.width + dx) * 4));
            }
            return this.transferSurface(dst, true, dx, dy, dw, dh, src.width * 4, src.address() + BigInt((sy * src.width + sx) * 4));
        }
        this.bindSurface(E.GL_READ_FRAMEBUFFER_EXT, src);
        this.bindSurface(E.GL_DRAW_FRAMEBUFFER_EXT, dst);
        try {
            return this.gl.stretchDirect3DSurfaces(sx, sy, sw, sh, dx, dy, dw, dh, filter === 2) ? D3D_OK : D3DERR_INVALIDCALL;
        } finally {
            this.bindSurface(E.GL_FRAMEBUFFER_EXT, peerObject<SurfaceResource>(this.colorTarget));
        }
    }

}

/** A D3DCOLOR as GL's RGBA floats. */
function argb(color: number): Float32Array {
    return new Float32Array([((color >>> 16) & 0xff) / 255, ((color >>> 8) & 0xff) / 255, (color & 0xff) / 255, (color >>> 24) / 255]);
}

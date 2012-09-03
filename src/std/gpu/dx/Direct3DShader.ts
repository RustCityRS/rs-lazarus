// Copied by rs-lazarus from its std/src/gpu/dx/Direct3DShader.ts into the RuneScape 2 (rev 733)
// client (built 2012-09-03), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Direct3D 9 shader bytecode translated to WGSL, for jagdx's IDirect3DDevice::CreateVertexShader and
// CreatePixelShader. Host code, not a Java port. Shader models 1.1 (vertex), 2.x and 3.0: a 3.0 shader's
// outputs (vertex) and inputs (pixel) are registers declared with their semantics.
//
// The client loads its shaders from the cache (the shaders archive's `dx` group) and hands the bytecode
// to the device, so whatever shaders a revision's cache holds run as they are: vs_1_1 to vs_2_x vertex
// shaders and ps_2_0 / ps_2_x pixel shaders, without flow control. A vertex shader and pixel shader become
// a TranslatedProgram (direct3DProgram), the vertex and fragment stages of indexed draws:
//
//   vertex: inputs `v0`..`v15` (vec4f lets bound to vertex attributes by their dcl usage), the address
//           register as `addr`, outputs the vars `oPos`, `oFog`, `oPts`, `oD0`, `oD1`, `oT0`..`oT7`.
//   pixel:  inputs `pv0`, `pv1` (colours) and `pt0`..`pt7` (texture coordinates), output var `oC0`,
//           sampler n as `texture<n>` / `sampler<n>`.
//
// The device keeps the half-pixel offset, 256 vertex constants and 32 pixel constants. The linked
// shader places the ranges each stage can read next to one another in the WebGPU uniform buffer.
//
// Anything else (ps_1_x, vs_3_0, ps_3_0, flow control, predication) is rejected with a Direct3DShaderError,
// which the device reports as D3DERR_INVALIDCALL: the client then goes without the effect.

import { ShaderStage, SamplerDimension, type TranslatedFragment, type TranslatedProgram } from '../TranslatedProgram';

import { GLX as E } from '../GlEnums';
import { textureTargetSlot } from '../GlState';
import direct3DHelpers from '../../wgsl/direct3DHelpers.wgsl' with { type: 'text' };

export class Direct3DShaderError extends Error {
}

/** A vertex shader input's declaration: D3DDECLUSAGE and usage index. */
export interface ShaderInput {
    readonly usage: number;
    readonly index: number;
}


export interface Direct3DShader {
    /** Unique per translated shader: part of the pipeline key. */
    readonly id: number;
    readonly stage: ShaderStage;
    readonly major: number;
    readonly minor: number;
    /** Number of device float constants this stage can address, including indirect reads. */
    readonly constantCount: number;
    /** Vertex shaders: input register -> declaration. */
    readonly inputs: ReadonlyMap<number, ShaderInput>;
    /** Clip W forwarded from POSITION0.w, or the float constant dotted with POSITION0 to produce it. */
    readonly positionW?: number;
    /** Pixel shaders: sampler register -> texture dimension. */
    readonly samplers: ReadonlyMap<number, SamplerDimension>;
    /** ps_3_0: input register -> the varying it reads (ps_2_x reads colours as v#, coordinates as t#). */
    readonly pixelInputs: ReadonlyMap<number, string>;
    /** WGSL statements (see above). */
    readonly body: string;
}

export const DIRECT3D_VERTEX_CONSTANTS = 256;
export const DIRECT3D_PIXEL_CONSTANTS = 32;
/** First vec4 of each constant bank in the permanent Direct3D device state. */
export const DIRECT3D_VERTEX_CONSTANT_BASE = 1;
export const DIRECT3D_PIXEL_CONSTANT_BASE = DIRECT3D_VERTEX_CONSTANT_BASE + DIRECT3D_VERTEX_CONSTANTS;

/** A negative register denotes W from the vertex position itself. */
const VERTEX_POSITION_W = -1;

const D3DDECLUSAGE_POSITION = 0;
const D3DDECLUSAGE_NORMAL = 3;
const D3DDECLUSAGE_TEXCOORD = 5;
const D3DDECLUSAGE_COLOR = 10;

/** What a vs_3_0 output register declared with a semantic writes. */
function outputFor(usage: number, index: number): string {
    if (usage === D3DDECLUSAGE_POSITION && index === 0) return 'oPos';
    if (usage === D3DDECLUSAGE_COLOR && index < 2) return 'oD' + index;
    if (usage === D3DDECLUSAGE_TEXCOORD && index < 8) return 'oT' + index;
    if (usage === 11) return 'oFog'; // FOG
    if (usage === 4) return 'oPts'; // PSIZE
    return 'oSink';
}

/** The varying a ps_3_0 input register declared with a semantic reads. */
function varyingFor(usage: number, index: number): string {
    if (usage === D3DDECLUSAGE_COLOR) return index === 0 ? 'v.color' : index === 1 ? 'v.specular' : 'vec4f(0.0)';
    if (usage === D3DDECLUSAGE_TEXCOORD && index < 8) return 'v.t' + index;
    if (usage === 11) return 'vec4f(v.fog)'; // FOG
    return 'vec4f(0.0, 0.0, 0.0, 1.0)';
}

/** The GL vertex attribute slot (indexed renderer) a shader input's declaration reads, or -1. */
function inputSlot(usage: number, index: number): number {
    if (usage === D3DDECLUSAGE_POSITION && index === 0) return 0;
    if (usage === D3DDECLUSAGE_COLOR && index === 0) return 1;
    if (usage === D3DDECLUSAGE_NORMAL && index === 0) return 2;
    if (usage === D3DDECLUSAGE_TEXCOORD && index < 3) return 3 + index;
    return -1;
}

function inputFallback(usage: number, index: number): string {
    if (usage === D3DDECLUSAGE_COLOR && index === 0) return 'u.currentColor';
    if (usage === D3DDECLUSAGE_NORMAL) return 'vec4f(u.currentNormal.xyz, 1.0)';
    if (usage === D3DDECLUSAGE_TEXCOORD && index < 3) return 'u.currentTex[' + index + ']';
    return 'vec4f(0.0, 0.0, 0.0, 1.0)';
}

/** D3D9 screen-space sprite draws sample ordinary 2D images with no perspective division across the sprite. */
function screenSpriteTest(vs: Direct3DShader, ps: Direct3DShader | null, registers: Float32Array): TranslatedProgram['screenSprite'] {
    if (vs.positionW === undefined || !ps?.samplers.size) return undefined;
    for (const { usage } of vs.inputs.values()) {
        if (usage !== D3DDECLUSAGE_POSITION && usage !== D3DDECLUSAGE_TEXCOORD && usage !== D3DDECLUSAGE_COLOR) return undefined;
    }
    for (const dimension of ps.samplers.values()) if (dimension !== SamplerDimension.TwoD) return undefined;
    const units = [...ps.samplers.keys()];
    const slot = textureTargetSlot(E.GL_TEXTURE_2D);
    const w = vs.positionW === VERTEX_POSITION_W ? undefined : (DIRECT3D_VERTEX_CONSTANT_BASE + vs.positionW) * 4;
    return state => {
        // FLOAT2/3 declarations supply w=1. Read the live matrix row when the shader transforms its positions.
        if (!state.vertexArray.enabled || state.vertexArray.size > 3) return false;
        if (w !== undefined && (registers[w] !== 0 || registers[w + 1] !== 0 || registers[w + 2] !== 0 || registers[w + 3] !== 1)) return false;
        for (const unit of units) {
            const image = state.units[unit]?.boundObjects[slot];
            if (!image || image.renderAttachment) return false;
        }
        return true;
    };
}

/**
 * A vertex shader and optional pixel shader as the program indexed draws run, over the device's
 * registers (PROGRAM_REGISTER_FLOATS floats, laid out as above).
 */
export function direct3DProgram(vs: Direct3DShader, ps: Direct3DShader | null, registers: Float32Array): TranslatedProgram {
    const inputs = [...vs.inputs].map(([register, { usage, index }]) => ({ name: 'v' + register, slot: inputSlot(usage, index), fallback: inputFallback(usage, index) }));
    let fragment: TranslatedFragment | null = null;
    if (ps !== null) {
        let body = '';
        if (ps.major >= 3) {
            for (const [register, varying] of ps.pixelInputs) body += 'let pv' + register + ' = ' + varying + ';\n';
        } else {
            body = 'let pv0 = v.color;\nlet pv1 = v.specular;\n';
            for (let n = 0; n < 8; n++) body += 'let pt' + n + ' = v.t' + n + ';\n';
        }
        body += 'var oC0 = vec4f(0.0);\n' + ps.body + 'outColor = oC0;\n';
        fragment = { body, samplers: ps.samplers, fixedFog: true };
    }
    const pixelBase = DIRECT3D_VERTEX_CONSTANT_BASE + vs.constantCount;
    const vertexConstants = registers.subarray(0, pixelBase * 4);
    const pixelStart = DIRECT3D_PIXEL_CONSTANT_BASE * 4;
    const pixelConstants = registers.subarray(pixelStart, pixelStart + (ps?.constantCount ?? 0) * 4);
    // Keep the permanent D3D register banks intact. A draw needs only the ranges its two shaders read.
    const constants = pixelConstants.length ? new Float32Array(vertexConstants.length + pixelConstants.length) : vertexConstants;
    return {
        key: 'd3d' + vs.id + ':' + (ps?.id ?? 0),
        globals: DIRECT3D_SHADER_HELPERS + '\nconst d3dPixelBase = ' + pixelBase + ';\n',
        vertex: { inputs, body: vs.body, direct3D: true },
        fragment,
        screenSprite: screenSpriteTest(vs, ps, registers),
        varyings: [],
        registers: constants,
        pack: pixelConstants.length ? () => {
            constants.set(vertexConstants);
            constants.set(pixelConstants, vertexConstants.length);
        } : undefined,
        normalMatrix: false,
    };
}

// D3DSHADER_PARAM_REGISTER_TYPE
const TEMP = 0;
const INPUT = 1;
const CONST = 2;
const ADDR = 3; // vertex shaders: a0; pixel shaders: TEXTURE (t#)
const RASTOUT = 4;
const ATTROUT = 5;
const TEXCRDOUT = 6;
const COLOROUT = 8;
const SAMPLER = 10;

// Operand counts (destination included) of the vs_1_x instructions, whose tokens carry no length.
const SM1_LENGTHS: Record<number, number> = {
    0: 0, 1: 2, 2: 3, 3: 3, 4: 4, 5: 3, 6: 2, 7: 2, 8: 3, 9: 3, 10: 3, 11: 3, 12: 3, 13: 3, 14: 2, 15: 2,
    16: 2, 17: 3, 18: 4, 19: 2, 20: 3, 21: 3, 22: 3, 23: 3, 24: 3, 31: 2, 78: 2, 79: 2, 81: 5
};

const OPCODE_NAMES: Record<number, string> = {
    25: 'call', 26: 'callnz', 27: 'loop', 28: 'ret', 29: 'endloop', 30: 'label', 38: 'rep', 39: 'endrep', 40: 'if', 41: 'ifc',
    42: 'else', 43: 'endif', 44: 'break', 45: 'breakc', 47: 'defb', 48: 'defi', 91: 'dsx', 92: 'dsy', 93: 'texldd', 94: 'setp', 95: 'texldl', 96: 'breakp'
};

let nextId = 1;

interface Source {
    readonly token: number;
    /** vs_2_x relative addressing: the address register's token. */
    readonly relative?: number;
}

function regType(token: number): number {
    return ((token >>> 28) & 7) | ((token >>> 8) & 0x18);
}

function regNumber(token: number): number {
    return token & 0x7ff;
}

function literal(x: number): string {
    if (Number.isNaN(x)) return '0.0';
    if (!Number.isFinite(x)) return x > 0 ? '0x1.fffffep+127f' : '-0x1.fffffep+127f';
    const s = String(Math.fround(x));
    return /[.e]/.test(s) ? s : s + '.0';
}

/** Translates Direct3D 9 shader bytecode. Throws Direct3DShaderError for what it does not support. */
export function translateDirect3DShader(bytes: Uint8Array): Direct3DShader {
    if (bytes.length < 8 || bytes.length % 4 !== 0) throw new Direct3DShaderError('bad shader size ' + bytes.length);
    const words = new Uint32Array(bytes.length / 4);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    for (let i = 0; i < words.length; i++) words[i] = view.getUint32(i * 4, true);
    const version = words[0];
    const kind = version >>> 16;
    if (kind !== 0xfffe && kind !== 0xffff) throw new Direct3DShaderError('not a shader: 0x' + version.toString(16));
    const stage = kind === 0xfffe ? ShaderStage.Vertex : ShaderStage.Fragment;
    const major = (version >>> 8) & 0xff;
    const minor = version & 0xff;
    if (stage === ShaderStage.Vertex ? major < 1 || major > 3 : major < 2 || major > 3) throw new Direct3DShaderError((stage === ShaderStage.Vertex ? 'vertex' : 'pixel') + ' shader ' + major + '.' + minor);
    return new Translator(words, stage, major, minor).run();
}

class Translator {
    private readonly inputs = new Map<number, ShaderInput>();
    private positionW?: Direct3DShader['positionW'];
    /** vs_3_0: output register -> the output it is declared as. */
    private readonly outputs = new Map<number, string>();
    private readonly pixelInputs = new Map<number, string>();
    private readonly samplers = new Map<number, SamplerDimension>();
    private readonly defs = new Map<number, string>();
    private readonly temps = new Set<number>();
    private usesAddress = false;
    private constantCount = 0;
    private code = '';
    private serial = 0;

    constructor(
        private readonly words: Uint32Array,
        private readonly stage: ShaderStage,
        private readonly major: number,
        private readonly minor: number
    ) {
    }

    run(): Direct3DShader {
        const w = this.words;
        let pos = 1;
        let ended = false;
        while (pos < w.length) {
            const token = w[pos++];
            const opcode = token & 0xffff;
            if (opcode === 0xffff) {
                ended = true;
                break;
            }
            if (opcode === 0xfffe) {
                pos += (token >>> 16) & 0x7fff; // comment (the constant table)
                continue;
            }
            let length: number;
            if (this.major >= 2) {
                length = (token >>> 24) & 0xf;
            } else {
                const known = SM1_LENGTHS[opcode];
                if (known === undefined) {
                    throw new Direct3DShaderError('unsupported vs_1_x instruction ' + opcode);
                }
                length = known;
            }
            if (pos + length > w.length) {
                throw new Direct3DShaderError('truncated instruction ' + opcode);
            }
            this.instruction(opcode, (token >>> 16) & 0xff, w.subarray(pos, pos + length));
            pos += length;
        }
        if (!ended) {
            throw new Direct3DShaderError('missing end token');
        }
        let prologue = '';
        for (const r of [...this.temps].sort((a, b) => a - b)) {
            prologue += 'var r' + r + ' = vec4f(0.0);\n';
        }
        if (this.usesAddress) {
            prologue += 'var addr = vec4i(0);\n';
        }
        if ([...this.outputs.values()].includes('oSink')) {
            prologue += 'var oSink = vec4f(0.0);\n';
        }
        const positionW = typeof this.positionW === 'number' && this.defs.has(this.positionW) ? undefined : this.positionW;
        return { id: nextId++, stage: this.stage, major: this.major, minor: this.minor, constantCount: this.constantCount, inputs: this.inputs, positionW, samplers: this.samplers, pixelInputs: this.pixelInputs, body: prologue + this.code };
    }

    // ---- operands ----------------------------------------------------------------------------

    /** The register a parameter token names, as a WGSL vec4f expression (no swizzle). */
    private register(token: number, relative?: number): string {
        const type = regType(token);
        const n = regNumber(token);
        const vertex = this.stage === ShaderStage.Vertex;
        switch (type) {
            case TEMP:
                this.temps.add(n);
                return 'r' + n;
            case INPUT:
                return vertex ? 'v' + n : 'pv' + n;
            case CONST: {
                const limit = vertex ? DIRECT3D_VERTEX_CONSTANTS - 1 : DIRECT3D_PIXEL_CONSTANTS - 1;
                const isRelative = vertex && ((token & 0x2000) !== 0 || relative !== undefined);
                if (isRelative) {
                    this.usesAddress = true;
                    this.constantCount = DIRECT3D_VERTEX_CONSTANTS;
                    let component = 'x';
                    if (relative !== undefined) {
                        if (regType(relative) !== ADDR) {
                            throw new Direct3DShaderError('relative address through register type ' + regType(relative));
                        }
                        component = 'xyzw'[(relative >>> 16) & 3];
                    }
                    return 'u.regs[' + DIRECT3D_VERTEX_CONSTANT_BASE + ' + clamp(addr.' + component + ' + ' + n + ', 0, ' + limit + ')]';
                }
                const def = this.defs.get(n);
                if (def !== undefined) {
                    return def;
                }
                if (n > limit) {
                    throw new Direct3DShaderError('constant c' + n);
                }
                this.constantCount = Math.max(this.constantCount, n + 1);
                return vertex ? 'u.regs[' + (DIRECT3D_VERTEX_CONSTANT_BASE + n) + ']' : 'u.regs[d3dPixelBase + ' + n + ']';
            }
            case ADDR:
                if (vertex) {
                    this.usesAddress = true;
                    return 'vec4f(addr)';
                }
                return 'pt' + n;
            default:
                throw new Direct3DShaderError('source register type ' + type);
        }
    }

    private source(src: Source): string {
        const token = src.token;
        const swizzleBits = (token >>> 16) & 0xff;
        let expr = this.register(token, src.relative);
        if (swizzleBits !== 0xe4) {
            let swizzle = '';
            for (let i = 0; i < 4; i++) {
                swizzle += 'xyzw'[(swizzleBits >>> (2 * i)) & 3];
            }
            expr = expr + '.' + swizzle;
        }
        const modifier = (token >>> 24) & 0xf;
        switch (modifier) {
            case 0:
                return expr;
            case 1:
                return '(-' + expr + ')';
            case 11:
                return 'abs(' + expr + ')';
            case 12:
                return '(-abs(' + expr + '))';
            default:
                throw new Direct3DShaderError('source modifier ' + modifier);
        }
    }

    /** The register `offset` places after a source's, with its swizzle and modifier (the m4x4 family). */
    private offsetSource(src: Source, offset: number): Source {
        return { token: (src.token & ~0x7ff) | (regNumber(src.token) + offset), relative: src.relative };
    }

    /** Reads an instruction's operand tokens into a destination and sources (vs_2_x relative tokens included). */
    private operands(params: Uint32Array, hasDestination = true): { dst: number; srcs: Source[] } {
        let i = 0;
        const dst = hasDestination ? params[i++] : 0;
        const srcs: Source[] = [];
        while (i < params.length) {
            const token = params[i++];
            if (this.major >= 2 && (token & 0x2000) !== 0) {
                srcs.push({ token, relative: params[i++] });
            } else {
                srcs.push({ token });
            }
        }
        if (hasDestination && (dst & 0x2000) !== 0) {
            throw new Direct3DShaderError('relative destination');
        }
        return { dst, srcs };
    }

    private destination(dst: number): string {
        const type = regType(dst);
        const n = regNumber(dst);
        if (this.stage === ShaderStage.Vertex) {
            switch (type) {
                case TEMP:
                    this.temps.add(n);
                    return 'r' + n;
                case RASTOUT:
                    if (n > 2) {
                        throw new Direct3DShaderError('oRast' + n);
                    }
                    return ['oPos', 'oFog', 'oPts'][n];
                case ATTROUT:
                    if (n > 1) {
                        throw new Direct3DShaderError('oD' + n);
                    }
                    return 'oD' + n;
                case TEXCRDOUT: {
                    if (this.major >= 3) {
                        // vs_3_0's o# registers: what their declarations say they are.
                        const output = this.outputs.get(n);
                        if (output === undefined) {
                            throw new Direct3DShaderError('undeclared output o' + n);
                        }
                        return output;
                    }
                    if (n > 7) {
                        throw new Direct3DShaderError('oT' + n);
                    }
                    return 'oT' + n;
                }
                default:
                    throw new Direct3DShaderError('vertex destination register type ' + type);
            }
        }
        if (type === TEMP) {
            this.temps.add(n);
            return 'r' + n;
        }
        if (type === COLOROUT && n === 0) {
            return 'oC0';
        }
        throw new Direct3DShaderError('pixel destination register type ' + type + ' #' + n);
    }

    /** Assigns a vec4f `value` to the destination token's register under its write mask and modifiers. */
    private write(dst: number, value: string): void {
        const shift = (dst >>> 24) & 0xf;
        if (shift !== 0) {
            throw new Direct3DShaderError('destination shift');
        }
        const modifier = (dst >>> 20) & 0xf;
        if (modifier & ~3) {
            throw new Direct3DShaderError('destination modifier ' + modifier);
        } // _sat (1), _pp (2)
        if (modifier & 1) {
            value = 'saturate(' + value + ')';
        }
        const mask = (dst >>> 16) & 0xf;
        if (mask === 0) {
            return;
        }
        if (this.stage === ShaderStage.Vertex && regType(dst) === ADDR) {
            // vs_1_1 `mov a0.x, src` truncates toward negative infinity.
            this.usesAddress = true;
            this.assign('addr', mask, 'vec4i(floor(' + value + '))');
            return;
        }
        this.assign(this.destination(dst), mask, value);
    }

    private assign(target: string, mask: number, value: string): void {
        if (mask === 0xf) {
            this.code += target + ' = ' + value + ';\n';
            return;
        }
        const t = 'x' + this.serial++;
        this.code += '{ let ' + t + ' = ' + value + ';';
        for (let i = 0; i < 4; i++) {
            if (mask & (1 << i)) {
                this.code += ' ' + target + '.' + 'xyzw'[i] + ' = ' + t + '.' + 'xyzw'[i] + ';';
            }
        }
        this.code += ' }\n';
    }

    // ---- instructions ------------------------------------------------------------------------

    /** Records the source of oPos.w for the D3D9 MOV, DP4 and M4x4 screen-space vertex transforms. */
    private clipWSource(opcode: number, dst: number, srcs: Source[]): Direct3DShader['positionW'] {
        // The identity transform requires an unmodified destination and direct, unmodified XYZW sources.
        if ((dst >>> 20 & 0xff) !== 0 || srcs.some(({ token }) => (token >>> 16 & 0xfff) !== 0xe4 || (token & 0x2000) !== 0)) {
            return undefined;
        }
        let input = srcs[0]?.token;
        let row = srcs[1]?.token;
        if (opcode === 9 && regType(input) === CONST) {
            [input, row] = [row, input];
        }
        if (regType(input) !== INPUT) {
            return undefined;
        }
        const semantic = this.inputs.get(regNumber(input));
        if (semantic?.usage !== D3DDECLUSAGE_POSITION || semantic.index !== 0) {
            return undefined;
        }
        if (opcode === 1) {
            return VERTEX_POSITION_W;
        }
        if ((opcode === 9 || opcode === 20) && regType(row) === CONST) {
            return regNumber(row) + (opcode === 20 ? 3 : 0);
        }
        return undefined;
    }

    private instruction(opcode: number, controls: number, params: Uint32Array): void {
        switch (opcode) {
            case 0: // nop
                return;
            case 31: // dcl
                this.declare(params);
                return;
            case 81: {
                // def: a literal constant for this shader, whatever the device's constant holds.
                const f = new Float32Array(params.slice(1, 5).buffer);
                this.defs.set(regNumber(params[0]), 'vec4f(' + Array.from(f, literal).join(', ') + ')');
                return;
            }
            case 47:
            case 48:
                return; // defb / defi: only flow control reads them, and that is rejected
            case 65:
                // texkill (its operand is a destination-format token): discard when any component is negative.
                this.code += 'if (any(' + this.register(params[0]) + ' < vec4f(0.0))) { discard; }\n';
                return;
            case 66:
                this.texld(controls, params);
                return;
        }
        if (OPCODE_NAMES[opcode] !== undefined) {
            throw new Direct3DShaderError('unsupported instruction ' + OPCODE_NAMES[opcode]);
        }
        const { dst, srcs } = this.operands(params);
        if (this.stage === ShaderStage.Vertex && (dst & 0x00080000) && (regType(dst) === RASTOUT || regType(dst) === TEXCRDOUT) && this.destination(dst) === 'oPos') {
            this.positionW = this.clipWSource(opcode, dst, srcs);
        }
        const s = (i: number) => {
            if (i >= srcs.length) {
                throw new Direct3DShaderError('instruction ' + opcode + ' lacks source ' + i);
            }
            return this.source(srcs[i]);
        };
        const splat = (scalar: string) => 'vec4f(' + scalar + ')';
        switch (opcode) {
            case 1: // mov
                this.write(dst, s(0));
                return;
            case 2:
                this.write(dst, s(0) + ' + ' + s(1));
                return;
            case 3:
                this.write(dst, s(0) + ' - ' + s(1));
                return;
            case 4: // mad
                this.write(dst, s(0) + ' * ' + s(1) + ' + ' + s(2));
                return;
            case 5:
                this.write(dst, s(0) + ' * ' + s(1));
                return;
            case 6: // rcp
                this.write(dst, splat('d3dRcp(' + s(0) + '.w)'));
                return;
            case 7: // rsq
                this.write(dst, splat('d3dRsq(' + s(0) + '.w)'));
                return;
            case 8:
                this.write(dst, splat('dot(' + s(0) + '.xyz, ' + s(1) + '.xyz)'));
                return;
            case 9:
                this.write(dst, splat('dot(' + s(0) + ', ' + s(1) + ')'));
                return;
            case 10:
                this.write(dst, 'min(' + s(0) + ', ' + s(1) + ')');
                return;
            case 11:
                this.write(dst, 'max(' + s(0) + ', ' + s(1) + ')');
                return;
            case 12: // slt
                this.write(dst, 'select(vec4f(0.0), vec4f(1.0), ' + s(0) + ' < ' + s(1) + ')');
                return;
            case 13: // sge
                this.write(dst, 'select(vec4f(0.0), vec4f(1.0), ' + s(0) + ' >= ' + s(1) + ')');
                return;
            case 14: // exp
                this.write(dst, splat('exp2(' + s(0) + '.w)'));
                return;
            case 15: // log
                this.write(dst, splat('d3dLog(' + s(0) + '.w)'));
                return;
            case 16:
                this.write(dst, 'd3dLit(' + s(0) + ')');
                return;
            case 17: // dst
                this.write(dst, 'vec4f(1.0, ' + s(0) + '.y * ' + s(1) + '.y, ' + s(0) + '.z, ' + s(1) + '.w)');
                return;
            case 18: // lrp: src0 * (src1 - src2) + src2
                this.write(dst, 'mix(' + s(2) + ', ' + s(1) + ', ' + s(0) + ')');
                return;
            case 19: // frc
                this.write(dst, s(0) + ' - floor(' + s(0) + ')');
                return;
            case 20:
            case 21:
            case 22:
            case 23:
            case 24: {
                // m4x4, m4x3, m3x4, m3x3, m3x2: rows are consecutive registers after src1.
                const rows = opcode === 20 || opcode === 22 ? 4 : opcode === 24 ? 2 : 3;
                const four = opcode === 20 || opcode === 21;
                const a = s(0);
                const parts: string[] = [];
                for (let r = 0; r < 4; r++) {
                    if (r >= rows) {
                        parts.push('0.0');
                        continue;
                    }
                    const b = this.source(this.offsetSource(srcs[1], r));
                    parts.push(four ? 'dot(' + a + ', ' + b + ')' : 'dot(' + a + '.xyz, ' + b + '.xyz)');
                }
                const mask = (dst >>> 16) & ((1 << rows) - 1);
                this.write((dst & ~0xf0000) | (mask << 16), 'vec4f(' + parts.join(', ') + ')');
                return;
            }
            case 32: // pow
                this.write(dst, splat('pow(abs(' + s(0) + '.w), ' + s(1) + '.w)'));
                return;
            case 33: // crs
                this.write(dst, 'vec4f(cross(' + s(0) + '.xyz, ' + s(1) + '.xyz), 0.0)');
                return;
            case 34: // sgn
                this.write(dst, 'sign(' + s(0) + ')');
                return;
            case 35:
                this.write(dst, 'abs(' + s(0) + ')');
                return;
            case 36: // nrm: the vector scaled by its xyz length's reciprocal
                this.write(dst, s(0) + ' * d3dRsq(dot(' + s(0) + '.xyz, ' + s(0) + '.xyz))');
                return;
            case 37: // sincos: x = cos, y = sin of the replicated source
                this.write(dst, 'vec4f(cos(' + s(0) + '.w), sin(' + s(0) + '.w), 0.0, 0.0)');
                return;
            case 46: // mova rounds to nearest
                this.usesAddress = true;
                this.assign('addr', (dst >>> 16) & 0xf, 'vec4i(round(' + s(0) + '))');
                return;
            case 78: // expp
                if (this.major >= 2) {
                    this.write(dst, splat('exp2(' + s(0) + '.w)'));
                } else {
                    this.write(dst, 'd3dExpp(' + s(0) + '.w)');
                }
                return;
            case 79: // logp
                if (this.major >= 2) {
                    this.write(dst, splat('d3dLog(' + s(0) + '.w)'));
                } else {
                    this.write(dst, 'd3dLogp(' + s(0) + '.w)');
                }
                return;
            case 80: // cnd
                this.write(dst, 'select(' + s(2) + ', ' + s(1) + ', ' + s(0) + ' > vec4f(0.5))');
                return;
            case 88: // cmp
                this.write(dst, 'select(' + s(2) + ', ' + s(1) + ', ' + s(0) + ' >= vec4f(0.0))');
                return;
            case 90: // dp2add
                this.write(dst, splat('dot(' + s(0) + '.xy, ' + s(1) + '.xy) + ' + s(2) + '.x'));
                return;
            default:
                throw new Direct3DShaderError('unsupported instruction ' + opcode);
        }
    }

    private declare(params: Uint32Array): void {
        const usage = params[0];
        const reg = params[1];
        const type = regType(reg);
        const n = regNumber(reg);
        if (type === SAMPLER) {
            const textureType = (usage >>> 27) & 0xf;
            const dimension: SamplerDimension | undefined = textureType === 2 ? SamplerDimension.TwoD : textureType === 3 ? SamplerDimension.Cube : textureType === 4 ? SamplerDimension.ThreeD : undefined;
            if (dimension === undefined) {
                throw new Direct3DShaderError('sampler type ' + textureType);
            }
            this.samplers.set(n, dimension);
            return;
        }
        const semantic = usage & 0x1f;
        const index = (usage >>> 16) & 0xf;
        if (this.stage === ShaderStage.Vertex) {
            if (type === TEXCRDOUT && this.major >= 3) {
                this.outputs.set(n, outputFor(semantic, index));
                return;
            }
            if (type !== INPUT) {
                throw new Direct3DShaderError('vertex declaration of register type ' + type);
            }
            this.inputs.set(n, { usage: semantic, index });
            return;
        }
        if (this.major >= 3) {
            if (type !== INPUT) {
                throw new Direct3DShaderError('pixel declaration of register type ' + type);
            }
            this.pixelInputs.set(n, varyingFor(semantic, index));
        }
        // ps_2_x inputs (t#, v#) need no declaration here: they are always interpolated.
    }

    private texld(controls: number, params: Uint32Array): void {
        if (this.stage !== ShaderStage.Fragment) {
            throw new Direct3DShaderError('texld in a vertex shader');
        }
        const { dst, srcs } = this.operands(params);
        if (srcs.length !== 2 || regType(srcs[1].token) !== SAMPLER) {
            throw new Direct3DShaderError('texld operands');
        }
        const sampler = regNumber(srcs[1].token);
        const dimension = this.samplers.get(sampler);
        if (dimension === undefined) {
            throw new Direct3DShaderError('texld of undeclared sampler s' + sampler);
        }
        const coord = this.source(srcs[0]);
        const c = 'x' + this.serial++;
        this.code += 'let ' + c + ' = ' + coord + ';\n';
        const lookup = dimension === SamplerDimension.TwoD ? (controls === 1 ? c + '.xy / ' + c + '.w' : c + '.xy') : controls === 1 ? c + '.xyz / ' + c + '.w' : c + '.xyz';
        let value: string;
        if (controls === 2) {
            value = 'textureSampleBias(texture' + sampler + ', sampler' + sampler + ', ' + lookup + ', ' + c + '.w)';
        } else if (controls <= 1) {
            value = 'textureSample(texture' + sampler + ', sampler' + sampler + ', ' + lookup + ')';
        } else {
            throw new Direct3DShaderError('texld controls ' + controls);
        }
        this.write(dst, 'sampleColor' + sampler + '(' + value + ')');
    }
}

/** WGSL helpers the translated bodies call. */
export const DIRECT3D_SHADER_HELPERS = direct3DHelpers;

// Copied by rs-lazarus from its std/src/gpu/ArbVertexProgram.ts into the RuneScape 3 (rev 799)
// client (built 2014-03-07), decompiled to TypeScript on 2026-12-28. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// GL_ARB_vertex_program (!!ARBvp1.0) programs translated to WGSL. Host code, not a Java port.
//
// Whatever vertex programs a client loads, from its cache (the shaders archive's `gl` group) or its own
// code, run as they are: the program becomes the vertex stage of indexed draws (TranslatedProgram.ts).
// Its registers (u.regs) hold program.local[0..95] from register 0 (the ProgramObject's local parameters
// alias them), then the GL state the program binds, which `pack` copies before each draw that changed it.
// The modelview, its inverse forms and the MVP come from the per-model transform and the projection from
// the uniform block, so a new model does not re-upload the registers.
//
// What the driver cannot provide (vertex blending, program.env, clip planes, the matrix palette) fails to
// translate with an ArbProgramError, which glProgramStringARB reports as GL_INVALID_OPERATION with the
// error position and string, as a GL that does not support the program would.

import { PROGRAM_LOCAL_PARAMETERS, type default as GlState } from './GlState';
import { PROGRAM_REGISTERS, type ProgramInput, type TranslatedProgram } from './TranslatedProgram';
import HELPERS from '../wgsl/arbVertexHelpers.wgsl' with { type: 'text' };

export class ArbProgramError extends Error {
    constructor(
        message: string,
        readonly position: number
    ) {
        super(message);
    }
}

const FIRST_STATE_REGISTER = PROGRAM_LOCAL_PARAMETERS;

type Pack = (s: GlState, out: Float32Array, at: number) => void;

/** Write a computed register without constructing a temporary array per draw. */
function write4(out: Float32Array, at: number, x: number, y: number, z: number, w: number): void {
    out[at] = x;
    out[at + 1] = y;
    out[at + 2] = z;
    out[at + 3] = w;
}

/** One element of a PARAM: a vec4f expression, and the register it reads directly, if any. */
interface ParamElement {
    readonly expr: string;
    readonly register?: number;
}

const NUMBER = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/;
const SWIZZLE = /^(?:[xyzw]|[xyzw]{4})$/;

let nextId = 1;

function literal(x: number): string {
    if (!Number.isFinite(x)) return x > 0 ? '0x1.fffffep+127f' : '-0x1.fffffep+127f';
    const s = String(Math.fround(x));
    return /[.e]/.test(s) ? s : s + '.0';
}

function vec4(values: readonly number[]): string {
    return 'vec4f(' + values.map(literal).join(', ') + ')';
}

/** Splits on commas outside brackets and braces. */
function splitOperands(text: string): string[] {
    const out: string[] = [];
    let depth = 0;
    let start = 0;
    for (let i = 0; i < text.length; i++) {
        const c = text[i];
        if (c === '[' || c === '{') depth++;
        else if (c === ']' || c === '}') depth--;
        else if (c === ',' && depth === 0) {
            out.push(text.slice(start, i).trim());
            start = i + 1;
        }
    }
    out.push(text.slice(start).trim());
    return out.filter(s => s !== '');
}

/** A 4x4 column-major inverse (identity when singular). */
function invert(m: Float32Array, inv: Float64Array): void {
    inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11] - m[13] * m[7] * m[10];
    inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11] + m[12] * m[7] * m[10];
    inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11] - m[12] * m[7] * m[9];
    inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10] + m[12] * m[6] * m[9];
    inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11] + m[13] * m[3] * m[10];
    inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11] - m[12] * m[3] * m[10];
    inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11] + m[12] * m[3] * m[9];
    inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10] - m[12] * m[2] * m[9];
    inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7] - m[13] * m[3] * m[6];
    inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7] + m[12] * m[3] * m[6];
    inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7] - m[12] * m[3] * m[5];
    inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6] + m[12] * m[2] * m[5];
    inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7] + m[9] * m[3] * m[6];
    inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7] - m[8] * m[3] * m[6];
    inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7] + m[8] * m[3] * m[5];
    inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6] - m[8] * m[2] * m[5];
    const det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
    if (det === 0) {
        inv.fill(0);
        inv[0] = inv[5] = inv[10] = inv[15] = 1;
        return;
    }
    for (let i = 0; i < 16; i++) inv[i] /= det;
}

/**
 * Translates an ARBvp1.0 program. `registers` (PROGRAM_REGISTER_FLOATS floats) become the program's u.regs:
 * its first PROGRAM_LOCAL_PARAMETERS vec4s are program.local.
 */
export function translateArbVertexProgram(source: string, registers: Float32Array): TranslatedProgram {
    return new ArbTranslator(source, registers).run();
}

class ArbTranslator {
    private readonly inputs = new Map<string, ProgramInput>();
    private readonly attribs = new Map<string, string>();
    private readonly params = new Map<string, ParamElement[]>();
    private readonly paramArrays = new Map<string, string>();
    private readonly temps = new Set<string>();
    private readonly addresses = new Set<string>();
    private readonly outputs = new Map<string, string>();
    private readonly aliases = new Map<string, string>();
    private readonly matrices = new Map<string, string>();
    private readonly inverses = new Map<string, { read: (s: GlState) => Float32Array; values: Float64Array }>();
    private readonly packs: Pack[] = [];
    private readonly stateRegisters = new Map<string, number>();
    private prologue = '';
    private code = '';
    private serial = 0;
    private positionInvariant = false;
    private normalMatrix = false;
    private position = 0;

    constructor(
        private readonly text: string,
        private readonly registers: Float32Array
    ) {
    }

    private error(message: string): never {
        throw new ArbProgramError(message, this.position);
    }

    run(): TranslatedProgram {
        const header = '!!ARBvp1.0';
        if (!this.text.startsWith(header)) {
            this.error('not an ARBvp1.0 program');
        }
        // Comments run to the end of their line; statements end with ';', the program with END.
        const text = this.text.slice(header.length).replace(/#[^\n]*/g, m => ' '.repeat(m.length));
        const end = /\bEND\b/.exec(text);
        if (end === null) {
            this.error('missing END');
        }
        let start = 0;
        const body = text.slice(0, end.index);
        for (let i = 0; i <= body.length; i++) {
            if (i < body.length && body[i] !== ';') {
                continue;
            }
            const statement = body.slice(start, i).trim();
            this.position = header.length + start;
            if (statement !== '') {
                this.statement(statement);
            }
            start = i + 1;
        }
        if (body.slice(start).trim() !== '') {
            this.error('statement without ;');
        }
        let tail = '';
        if (this.positionInvariant) {
            tail = 'oPos = u.projection * (t.modelview * ' + this.input(0, 'vec4f(0.0, 0.0, 0.0, 1.0)') + ');\n';
        }
        const inverses = [...this.inverses.values()];
        const packs = this.packs;
        const registers = this.registers;
        return {
            key: 'arb' + nextId++,
            globals: HELPERS,
            vertex: { inputs: [...this.inputs.values()], body: this.prologue + this.code + tail, direct3D: false },
            fragment: null,
            varyings: [],
            registers,
            normalMatrix: this.normalMatrix,
            pack:
                packs.length === 0
                    ? undefined
                    : (s: GlState) => {
                        for (let i = 0; i < inverses.length; i++) {
                            const { read, values } = inverses[i];
                            invert(read(s), values);
                        }
                        for (let i = 0; i < packs.length; i++) {
                            packs[i](s, registers, (FIRST_STATE_REGISTER + i) * 4);
                        }
                    },
        };
    }

    // ---- declarations ----------------------------------------------------------------------------

    private statement(statement: string): void {
        const m = /^([A-Za-z_][A-Za-z0-9_]*)\s*([\s\S]*)$/.exec(statement);
        if (m === null) {
            this.error('bad statement: ' + statement);
        }
        const keyword = m[1];
        const rest = m[2].trim();
        switch (keyword) {
            case 'OPTION':
                if (rest === 'ARB_position_invariant') {
                    this.positionInvariant = true;
                } else {
                    this.error('unsupported option ' + rest);
                }
                return;
            case 'ATTRIB': {
                const d = /^(\w+)\s*=\s*([\s\S]+)$/.exec(rest);
                if (d === null) {
                    this.error('bad ATTRIB');
                }
                this.declare(d[1]);
                this.attribs.set(d[1], this.attribBinding(d[2].replace(/\s+/g, '')));
                return;
            }
            case 'PARAM': {
                const d = /^(\w+)\s*(\[\s*(\d*)\s*\])?\s*=\s*([\s\S]+)$/.exec(rest);
                if (d === null) {
                    this.error('bad PARAM');
                }
                this.declare(d[1]);
                const value = d[4].trim();
                let elements: ParamElement[];
                if (d[2] !== undefined) {
                    if (!value.startsWith('{') || !value.endsWith('}')) {
                        this.error('PARAM array without { }');
                    }
                    elements = splitOperands(value.slice(1, -1)).flatMap(item => this.paramBinding(item));
                    if (d[3] !== '' && Number(d[3]) !== elements.length) {
                        this.error('PARAM ' + d[1] + ' has ' + elements.length + ' elements, not ' + d[3]);
                    }
                } else {
                    elements = value.startsWith('{') ? [{ expr: this.vectorConstant(value) }] : this.paramBinding(value);
                    if (elements.length !== 1) {
                        this.error('PARAM ' + d[1] + ' binds ' + elements.length + ' vectors');
                    }
                }
                this.params.set(d[1], elements);
                return;
            }
            case 'TEMP':
            case 'ADDRESS':
                for (const name of rest.split(',').map(s => s.trim())) {
                    if (!/^\w+$/.test(name)) {
                        this.error('bad ' + keyword + ' name ' + name);
                    }
                    this.declare(name);
                    if (keyword === 'TEMP') {
                        this.temps.add(name);
                        this.prologue += 'var r_' + name + ' = vec4f(0.0);\n';
                    } else {
                        this.addresses.add(name);
                        this.prologue += 'var a_' + name + ' = vec4i(0);\n';
                    }
                }
                return;
            case 'OUTPUT': {
                const d = /^(\w+)\s*=\s*([\s\S]+)$/.exec(rest);
                if (d === null) {
                    this.error('bad OUTPUT');
                }
                this.declare(d[1]);
                this.outputs.set(d[1], this.resultBinding(d[2].replace(/\s+/g, '')));
                return;
            }
            case 'ALIAS': {
                const d = /^(\w+)\s*=\s*(\w+)$/.exec(rest);
                if (d === null) {
                    this.error('bad ALIAS');
                }
                this.declare(d[1]);
                this.aliases.set(d[1], d[2]);
                return;
            }
        }
        this.instruction(keyword, splitOperands(rest));
    }

    private declare(name: string): void {
        if (this.attribs.has(name) || this.params.has(name) || this.temps.has(name) || this.addresses.has(name) || this.outputs.has(name) || this.aliases.has(name)) {
            this.error('redeclared ' + name);
        }
    }

    /** The let a vertex attribute is read through (GL array slot, else the current value). */
    private input(slot: number, fallback: string): string {
        const key = slot >= 0 ? 'slot' + slot : fallback;
        let input = this.inputs.get(key);
        if (input === undefined) {
            input = { name: 'in' + this.inputs.size, slot, fallback };
            this.inputs.set(key, input);
        }
        return input.name;
    }

    private attribBinding(binding: string): string {
        const texcoord = (n: number) => (n < 3 ? this.input(3 + n, 'u.currentTex[' + n + ']') : this.input(-1, 'vec4f(0.0, 0.0, 0.0, 1.0)'));
        if (binding === 'vertex.position') {
            return this.input(0, 'vec4f(0.0, 0.0, 0.0, 1.0)');
        }
        if (binding === 'vertex.color' || binding === 'vertex.color.primary') {
            return this.input(1, 'u.currentColor');
        }
        if (binding === 'vertex.color.secondary') {
            return this.input(-1, 'vec4f(0.0, 0.0, 0.0, 1.0)');
        }
        if (binding === 'vertex.normal') {
            return this.input(2, 'vec4f(u.currentNormal.xyz, 1.0)');
        }
        if (binding === 'vertex.fogcoord') {
            return this.input(-1, 'vec4f(0.0, 0.0, 0.0, 1.0)');
        }
        if (binding === 'vertex.texcoord') {
            return texcoord(0);
        }
        let m = /^vertex\.texcoord\[(\d+)\]$/.exec(binding);
        if (m !== null) {
            return texcoord(Number(m[1]));
        }
        m = /^vertex\.attrib\[(\d+)\]$/.exec(binding);
        if (m !== null) {
            // Conventional aliasing: 0 position, 2 normal, 3 colour, 8+n texture coordinate n.
            const n = Number(m[1]);
            if (n === 0) {
                return this.attribBinding('vertex.position');
            }
            if (n === 2) {
                return this.attribBinding('vertex.normal');
            }
            if (n === 3) {
                return this.attribBinding('vertex.color');
            }
            if (n >= 8 && n < 16) {
                return texcoord(n - 8);
            }
            return this.input(-1, 'vec4f(0.0, 0.0, 0.0, 1.0)');
        }
        return this.error('unsupported attribute ' + binding);
    }

    private resultBinding(binding: string): string {
        if (binding === 'result.position') {
            return 'oPos';
        }
        if (/^result\.color(\.front)?(\.primary)?$/.test(binding)) {
            return 'oD0';
        }
        if (/^result\.color(\.front)?\.secondary$/.test(binding)) {
            return 'oD1';
        }
        if (/^result\.color\.back(\.primary|\.secondary)?$/.test(binding)) {
            // Two-sided lighting is not drawn: back colours go nowhere.
            const name = 'oBack' + this.serial++;
            this.prologue += 'var ' + name + ' = vec4f(0.0);\n';
            return name;
        }
        if (binding === 'result.fogcoord') {
            return 'oFog';
        }
        if (binding === 'result.pointsize') {
            return 'oPts';
        }
        if (binding === 'result.texcoord') {
            return 'oT0';
        }
        const m = /^result\.texcoord\[(\d+)\]$/.exec(binding);
        if (m !== null && Number(m[1]) < 8) {
            return 'oT' + m[1];
        }
        return this.error('unsupported result ' + binding);
    }

    private vectorConstant(text: string): string {
        const values = splitOperands(text.slice(1, -1)).map(v => {
            if (!NUMBER.test(v)) {
                this.error('bad constant ' + v);
            }
            return Number(v);
        });
        if (values.length < 1 || values.length > 4) {
            this.error('bad vector constant ' + text);
        }
        const filled = [0, 0, 0, 1];
        values.forEach((v, i) => (filled[i] = v));
        return vec4(filled);
    }

    /** A register mirroring GL state, written by `pack` before draws. */
    private stateRegister(key: string, pack: Pack): ParamElement {
        let register = this.stateRegisters.get(key);
        if (register === undefined) {
            register = FIRST_STATE_REGISTER + this.packs.length;
            if (register >= PROGRAM_REGISTERS) {
                this.error('too much GL state bound');
            }
            this.stateRegisters.set(key, register);
            this.packs.push(pack);
        }
        return { expr: 'u.regs[' + register + ']', register };
    }

    /** The vectors a PARAM binding names (several for ranges and whole matrices). */
    private paramBinding(text: string): ParamElement[] {
        const binding = text.replace(/\s+/g, '');
        if (NUMBER.test(binding)) {
            return [{ expr: vec4([Number(binding), Number(binding), Number(binding), Number(binding)]) }];
        }
        if (binding.startsWith('{')) {
            return [{ expr: this.vectorConstant(binding) }];
        }
        let m = /^program\.local\[(\d+)(?:\.\.(\d+))?\]$/.exec(binding);
        if (m !== null) {
            const first = Number(m[1]);
            const last = m[2] === undefined ? first : Number(m[2]);
            if (last < first || last >= PROGRAM_LOCAL_PARAMETERS) {
                this.error('program.local out of range');
            }
            const out: ParamElement[] = [];
            for (let i = first; i <= last; i++) {
                out.push({ expr: 'u.regs[' + i + ']', register: i });
            }
            return out;
        }
        if (/^program\.env\[/.test(binding)) {
            this.error('program.env is not supported');
        }
        if (binding.startsWith('state.matrix.')) {
            return this.matrixRows(binding);
        }
        return [this.stateVector(binding)];
    }

    private stateVector(binding: string): ParamElement {
        const v4 = (get: (s: GlState) => Float32Array): Pack => (s, out, at) => out.set(get(s), at);
        let m = /^state\.material(?:\.front|\.back)?\.(ambient|diffuse|specular|emission|shininess)$/.exec(binding);
        if (m !== null) {
            const what = m[1] as 'ambient' | 'diffuse' | 'specular' | 'emission' | 'shininess';
            if (what === 'shininess') {
                return this.stateRegister(binding, (s, out, at) => write4(out, at, s.materialFront.shininess, 0, 0, 1));
            }
            return this.stateRegister(binding, v4(s => s.materialFront[what]));
        }
        m = /^state\.light\[(\d+)\]\.(ambient|diffuse|specular|position|attenuation|spot\.direction|half)$/.exec(binding);
        if (m !== null) {
            const n = Number(m[1]);
            const what = m[2];
            if (n >= 8) {
                this.error('state.light[' + n + ']');
            }
            if (what === 'attenuation') {
                return this.stateRegister(binding, (s, out, at) => {
                    const l = s.lights[n];
                    write4(out, at, l.constantAttenuation, l.linearAttenuation, l.quadraticAttenuation, l.spotExponent);
                });
            }
            if (what === 'spot.direction') {
                return this.stateRegister(binding, (s, out, at) => {
                    const l = s.lights[n];
                    write4(out, at, l.spotDirection[0], l.spotDirection[1], l.spotDirection[2], Math.cos((l.spotCutoff * Math.PI) / 180));
                });
            }
            if (what === 'half') {
                return this.stateRegister(binding, (s, out, at) => {
                    // Infinite viewer: normalize(light direction + (0, 0, 1)).
                    const p = s.lights[n].position;
                    const len = Math.hypot(p[0], p[1], p[2]) || 1;
                    const x = p[0] / len, y = p[1] / len, z = p[2] / len + 1;
                    const hl = Math.hypot(x, y, z) || 1;
                    write4(out, at, x / hl, y / hl, z / hl, 1);
                });
            }
            const key = what as 'ambient' | 'diffuse' | 'specular' | 'position';
            return this.stateRegister(binding, v4(s => s.lights[n][key]));
        }
        if (binding === 'state.lightmodel.ambient') {
            return this.stateRegister(binding, v4(s => s.lightModelAmbient));
        }
        if (/^state\.lightmodel(?:\.front|\.back)?\.scenecolor$/.test(binding)) {
            return this.stateRegister(binding, (s, out, at) => {
                const m0 = s.materialFront;
                const a = s.lightModelAmbient;
                write4(out, at, m0.emission[0] + a[0] * m0.ambient[0], m0.emission[1] + a[1] * m0.ambient[1], m0.emission[2] + a[2] * m0.ambient[2], m0.diffuse[3]);
            });
        }
        m = /^state\.lightprod\[(\d+)\](?:\.front|\.back)?\.(ambient|diffuse|specular)$/.exec(binding);
        if (m !== null) {
            const n = Number(m[1]);
            const what = m[2] as 'ambient' | 'diffuse' | 'specular';
            if (n >= 8) {
                this.error('state.lightprod[' + n + ']');
            }
            return this.stateRegister(binding, (s, out, at) => {
                const l = s.lights[n][what];
                const mat = s.materialFront[what];
                write4(out, at, l[0] * mat[0], l[1] * mat[1], l[2] * mat[2], what === 'diffuse' ? mat[3] : l[3] * mat[3]);
            });
        }
        m = /^state\.texgen(?:\[(\d+)\])?\.(eye|object)\.([strq])$/.exec(binding);
        if (m !== null) {
            const unit = Number(m[1] ?? 0);
            const coord = 'strq'.indexOf(m[3]);
            const eye = m[2] === 'eye';
            return this.stateRegister(binding, (s, out, at) => {
                const g = s.units[Math.min(unit, s.units.length - 1)].gen[coord];
                out.set(eye ? g.eyePlane : g.objectPlane, at);
            });
        }
        if (binding === 'state.fog.color') {
            return this.stateRegister(binding, v4(s => s.fog.color));
        }
        if (binding === 'state.fog.params') {
            return this.stateRegister(binding, (s, out, at) => write4(out, at, s.fog.density, s.fog.start, s.fog.end, 1 / (s.fog.end - s.fog.start)));
        }
        if (binding === 'state.point.size') {
            return this.stateRegister(binding, (_s, out, at) => write4(out, at, 1, 0, 8192, 0));
        }
        if (binding === 'state.point.attenuation') {
            return this.stateRegister(binding, (_s, out, at) => write4(out, at, 1, 0, 0, 1));
        }
        return this.error('unsupported state ' + binding);
    }

    /** The rows a state.matrix binding names. */
    private matrixRows(binding: string): ParamElement[] {
        const m = /^state\.matrix\.(modelview|projection|mvp|texture|program|palette)(?:\[(\d+)\])?(?:\.(inverse|transpose|invtrans))?(?:\.row\[(\d+)(?:\.\.(\d+))?\])?$/.exec(binding);
        if (m === null) {
            this.error('bad matrix binding ' + binding);
        }
        const [, name, indexText, modifier = '', firstText, lastText] = m;
        const index = indexText === undefined ? 0 : Number(indexText);
        const first = firstText === undefined ? 0 : Number(firstText);
        const last = firstText === undefined ? 3 : lastText === undefined ? first : Number(lastText);
        if (last > 3 || last < first) {
            this.error('bad matrix rows ' + binding);
        }
        let rows: (r: number) => ParamElement;
        if ((name === 'modelview' && index === 0) || name === 'mvp') {
            // On the GPU: the per-model transform, its normal matrix (the inverse transpose) and the projection.
            let matrix: string;
            if (name === 'modelview') {
                if (modifier === 'inverse' || modifier === 'invtrans') {
                    this.normalMatrix = true;
                }
                matrix = modifier === 'inverse' ? 't.normalMatrix' : modifier === 'invtrans' ? 'transpose(t.normalMatrix)' : modifier === 'transpose' ? 't.modelview' : 'transpose(t.modelview)';
            } else {
                if (modifier === 'inverse' || modifier === 'invtrans') {
                    this.error('state.matrix.mvp.' + modifier + ' is not supported');
                }
                matrix = modifier === 'transpose' ? '(u.projection * t.modelview)' : 'transpose(u.projection * t.modelview)';
            }
            let rowsName = this.matrices.get(matrix);
            if (rowsName === undefined) {
                rowsName = 'mrows' + this.matrices.size;
                this.matrices.set(matrix, rowsName);
                this.prologue += 'let ' + rowsName + ' = ' + matrix + ';\n';
            }
            const rowsOf = rowsName;
            rows = r => ({ expr: rowsOf + '[' + r + ']' });
        } else if (name === 'projection' || name === 'texture') {
            // All rows of an inverse and its transpose share one inversion per pack.
            const read = (s: GlState) => name === 'projection' ? s.projection : s.textureMatrix(Math.min(index, s.units.length - 1));
            let inverse: Float64Array | undefined;
            if (modifier === 'inverse' || modifier === 'invtrans') {
                const key = name + index;
                inverse = this.inverses.get(key)?.values;
                if (inverse === undefined) {
                    inverse = new Float64Array(16);
                    this.inverses.set(key, { read, values: inverse });
                }
            }
            const transposed = modifier === 'transpose' || modifier === 'invtrans';
            rows = r => this.stateRegister(binding.replace(/\.row\[.*$/, '') + '#' + r, (s, out, at) => {
                const mat = inverse ?? read(s);
                if (transposed) {
                    const col = 4 * r;
                    write4(out, at, mat[col], mat[col + 1], mat[col + 2], mat[col + 3]);
                } else {
                    write4(out, at, mat[r], mat[4 + r], mat[8 + r], mat[12 + r]);
                }
            });
        } else {
            return this.error('unsupported matrix ' + binding);
        }
        const out: ParamElement[] = [];
        for (let r = first; r <= last; r++) {
            out.push(rows(r));
        }
        return out;
    }

    // ---- instructions ----------------------------------------------------------------------------

    private resolveName(name: string): string {
        let n = name;
        for (let i = 0; i < 16 && this.aliases.has(n); i++) {
            n = this.aliases.get(n)!;
        }
        return n;
    }

    /** A source operand as a vec4f expression. */
    private source(text: string): string {
        let operand = text.replace(/\s+/g, '');
        let negate = false;
        if (operand.startsWith('-')) {
            negate = true;
            operand = operand.slice(1);
        } else if (operand.startsWith('+')) {
            operand = operand.slice(1);
        }
        let expr: string;
        let swizzle = '';
        if (NUMBER.test(operand)) {
            expr = vec4([Number(operand), Number(operand), Number(operand), Number(operand)]);
        } else if (operand.startsWith('{')) {
            const close = operand.indexOf('}');
            expr = this.vectorConstant(operand.slice(0, close + 1));
            const rest = operand.slice(close + 1);
            if (rest !== '') {
                if (!rest.startsWith('.') || !SWIZZLE.test(rest.slice(1))) {
                    this.error('bad operand ' + text);
                }
                swizzle = rest.slice(1);
            }
        } else {
            // A trailing swizzle is the last '.' segment outside brackets, when it is one.
            let depth = 0;
            let dot = -1;
            for (let i = operand.length - 1; i >= 0; i--) {
                const c = operand[i];
                if (c === ']') {
                    depth++;
                } else if (c === '[') {
                    depth--;
                } else if (c === '.' && depth === 0) {
                    dot = i;
                    break;
                }
            }
            let base = operand;
            if (dot >= 0 && SWIZZLE.test(operand.slice(dot + 1))) {
                base = operand.slice(0, dot);
                swizzle = operand.slice(dot + 1);
            }
            expr = this.sourceBase(base);
        }
        if (swizzle.length === 1) {
            swizzle = swizzle.repeat(4);
        }
        if (swizzle !== '' && swizzle !== 'xyzw') {
            expr = expr + '.' + swizzle;
        }
        return negate ? '(-' + expr + ')' : expr;
    }

    private sourceBase(text: string): string {
        if (text.startsWith('vertex.')) {
            return this.attribBinding(text);
        }
        if (text.startsWith('state.') || text.startsWith('program.')) {
            const elements = this.paramBinding(text);
            if (elements.length !== 1) {
                this.error(text + ' is not one vector');
            }
            return elements[0].expr;
        }
        const indexed = /^(\w+)\[(.+)\]$/.exec(text);
        const name = this.resolveName(indexed === null ? text : indexed[1]);
        if (indexed !== null) {
            const elements = this.params.get(name);
            if (elements === undefined) {
                this.error(name + ' is not a PARAM array');
            }
            const index = indexed[2];
            if (/^\d+$/.test(index)) {
                const i = Number(index);
                if (i >= elements.length) {
                    this.error(name + '[' + i + '] out of range');
                }
                return elements[i].expr;
            }
            const rel = /^(\w+)\.x(?:([+-])(\d+))?$/.exec(index);
            if (rel === null) {
                this.error('bad index ' + index);
            }
            const address = this.resolveName(rel[1]);
            if (!this.addresses.has(address)) {
                this.error(address + ' is not an ADDRESS');
            }
            const offset = rel[2] === undefined ? 0 : (rel[2] === '-' ? -1 : 1) * Number(rel[3]);
            const at = 'clamp(a_' + address + '.x + ' + offset + ', 0, ' + (elements.length - 1) + ')';
            // Consecutive registers index u.regs; anything else becomes an array.
            const base = elements[0].register;
            if (base !== undefined && elements.every((e, i) => e.register === base + i)) {
                return 'u.regs[' + base + ' + ' + at + ']';
            }
            let array = this.paramArrays.get(name);
            if (array === undefined) {
                array = 'parr_' + name;
                this.paramArrays.set(name, array);
                this.prologue += 'let ' + array + ' = array<vec4f, ' + elements.length + '>(' + elements.map(e => e.expr).join(', ') + ');\n';
            }
            return array + '[' + at + ']';
        }
        if (this.temps.has(name)) {
            return 'r_' + name;
        }
        const attrib = this.attribs.get(name);
        if (attrib !== undefined) {
            return attrib;
        }
        const param = this.params.get(name);
        if (param !== undefined) {
            if (param.length !== 1) {
                this.error(name + ' is an array');
            }
            return param[0].expr;
        }
        if (this.outputs.has(name)) {
            this.error('output ' + name + ' read');
        }
        return this.error('undeclared ' + name);
    }

    /** A destination: the WGSL variable and write mask. */
    private destination(text: string): { target: string; mask: number; address: boolean } {
        const operand = text.replace(/\s+/g, '');
        let base = operand;
        let mask = 0xf;
        // A write mask is a last segment of x, y, z, w in order (result.position's segments are words).
        const dot = operand.lastIndexOf('.');
        const suffix = dot >= 0 ? operand.slice(dot + 1) : '';
        if (suffix !== '' && /^x?y?z?w?$/.test(suffix)) {
            base = operand.slice(0, dot);
            mask = 0;
            for (const c of suffix) {
                mask |= 1 << 'xyzw'.indexOf(c);
            }
        }
        if (base.startsWith('result.')) {
            return { target: this.resultBinding(base), mask, address: false };
        }
        const name = this.resolveName(base);
        if (this.temps.has(name)) {
            return { target: 'r_' + name, mask, address: false };
        }
        const output = this.outputs.get(name);
        if (output !== undefined) {
            return { target: output, mask, address: false };
        }
        if (this.addresses.has(name)) {
            return { target: 'a_' + name, mask, address: true };
        }
        return this.error('bad destination ' + text);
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

    private instruction(op: string, operands: string[]): void {
        const counts: Record<string, number> = {
            ABS: 2, ADD: 3, ARL: 2, DP3: 3, DP4: 3, DPH: 3, DST: 3, EX2: 2, EXP: 2, FLR: 2, FRC: 2, LG2: 2, LIT: 2, LOG: 2,
            MAD: 4, MAX: 3, MIN: 3, MOV: 2, MUL: 3, POW: 3, RCP: 2, RSQ: 2, SGE: 3, SLT: 3, SUB: 3, SWZ: 6, XPD: 3
        };
        const count = counts[op];
        if (count === undefined) {
            this.error('unknown instruction ' + op);
        }
        if (operands.length !== count) {
            this.error(op + ' takes ' + count + ' operands');
        }
        const dst = this.destination(operands[0]);
        if (dst.address !== (op === 'ARL')) {
            this.error(op === 'ARL' ? 'ARL writes an ADDRESS' : op + ' writes an ADDRESS');
        }
        if (op === 'SWZ') {
            this.assign(dst.target, dst.mask, this.extendedSwizzle(operands[1], operands.slice(2)));
            return;
        }
        const s = (i: number) => this.source(operands[1 + i]);
        const splat = (scalar: string) => 'vec4f(' + scalar + ')';
        let value: string;
        switch (op) {
            case 'ABS':
                value = 'abs(' + s(0) + ')';
                break;
            case 'ADD':
                value = s(0) + ' + ' + s(1);
                break;
            case 'SUB':
                value = s(0) + ' - ' + s(1);
                break;
            case 'MUL':
                value = s(0) + ' * ' + s(1);
                break;
            case 'MAD':
                value = s(0) + ' * ' + s(1) + ' + ' + s(2);
                break;
            case 'MIN':
                value = 'min(' + s(0) + ', ' + s(1) + ')';
                break;
            case 'MAX':
                value = 'max(' + s(0) + ', ' + s(1) + ')';
                break;
            case 'MOV':
                value = s(0);
                break;
            case 'DP3':
                value = splat('dot(' + s(0) + '.xyz, ' + s(1) + '.xyz)');
                break;
            case 'DP4':
                value = splat('dot(' + s(0) + ', ' + s(1) + ')');
                break;
            case 'DPH': {
                const b = s(1);
                value = splat('dot(' + s(0) + '.xyz, ' + b + '.xyz) + ' + b + '.w');
                break;
            }
            case 'DST':
                value = 'vec4f(1.0, ' + s(0) + '.y * ' + s(1) + '.y, ' + s(0) + '.z, ' + s(1) + '.w)';
                break;
            case 'EX2':
                value = splat('exp2(' + s(0) + '.x)');
                break;
            case 'EXP':
                value = 'arbExp(' + s(0) + '.x)';
                break;
            case 'LG2':
                value = splat('arbLg2(' + s(0) + '.x)');
                break;
            case 'LOG':
                value = 'arbLog(' + s(0) + '.x)';
                break;
            case 'FLR':
                value = 'floor(' + s(0) + ')';
                break;
            case 'FRC':
                value = s(0) + ' - floor(' + s(0) + ')';
                break;
            case 'LIT':
                value = 'arbLit(' + s(0) + ')';
                break;
            case 'POW':
                value = splat('pow(' + s(0) + '.x, ' + s(1) + '.x)');
                break;
            case 'RCP':
                value = splat('arbRcp(' + s(0) + '.x)');
                break;
            case 'RSQ':
                value = splat('arbRsq(' + s(0) + '.x)');
                break;
            case 'SGE':
                value = 'select(vec4f(0.0), vec4f(1.0), ' + s(0) + ' >= ' + s(1) + ')';
                break;
            case 'SLT':
                value = 'select(vec4f(0.0), vec4f(1.0), ' + s(0) + ' < ' + s(1) + ')';
                break;
            case 'XPD':
                value = 'vec4f(cross(' + s(0) + '.xyz, ' + s(1) + '.xyz), 0.0)';
                break;
            case 'ARL':
                this.assign(dst.target, dst.mask, 'vec4i(floor(' + s(0) + '.xxxx))');
                return;
            default:
                return this.error('unknown instruction ' + op);
        }
        this.assign(dst.target, dst.mask, value);
    }

    private extendedSwizzle(src: string, selectors: string[]): string {
        const v = this.source(src);
        const parts = selectors.map(sel => {
            const s = sel.replace(/\s+/g, '');
            const negate = s.startsWith('-');
            const c = s.replace(/^[-+]/, '');
            let value: string;
            if (c === '0' || c === '1') {
                value = c + '.0';
            } else if (/^[xyzw]$/.test(c)) {
                value = v + '.' + c;
            } else {
                return this.error('bad SWZ selector ' + sel);
            }
            return negate ? '-' + value : value;
        });
        return 'vec4f(' + parts.join(', ') + ')';
    }
}

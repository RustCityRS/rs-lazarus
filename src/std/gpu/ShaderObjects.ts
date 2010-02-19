// Copied by rs-lazarus from its std/src/gpu/ShaderObjects.ts into the RuneScape 2 (rev 592) client
// (built 2010-02-19), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// GL_ARB_shader_objects / GL_ARB_fragment_shader. Both immediate and indexed draws use the GLSL type checker.
import { GLX as E } from './GlEnums';
import { GlslError, GlslLinked, parseGlsl, UniformKind, type GlslShader as ParsedShader } from './gl/GlslTranslator';
import { PROGRAM_REGISTER_FLOATS, samplerBindings, ShaderStage, type TranslatedProgram } from './TranslatedProgram';

const SAMPLER_TARGETS = {
    [UniformKind.Sampler2D]: E.GL_TEXTURE_2D,
    [UniformKind.Sampler3D]: E.GL_TEXTURE_3D,
    [UniformKind.SamplerCube]: E.GL_TEXTURE_CUBE_MAP,
};

function isSampler(kind: UniformKind): kind is keyof typeof SAMPLER_TARGETS {
    return kind >= UniformKind.Sampler2D && kind <= UniformKind.SamplerCube;
}

export class GlslShader {
    source = '';
    compiled = false;
    log = '';
    parsed: ParsedShader | null = null;
    deleted = false;

    constructor(
        readonly handle: bigint,
        readonly type: number
    ) {
    }

    /** OpenGL 2.0 glCompileShader parses the shader source and records its compile status. */
    compile(): void {
        this.parsed = null;
        this.compiled = false;
        const vertex = this.type === E.GL_VERTEX_SHADER_ARB;
        if (!vertex && this.type !== E.GL_FRAGMENT_SHADER_ARB) {
            this.log = 'WebGpuGL: shader type ' + this.type;
            return;
        }
        try {
            this.parsed = parseGlsl(this.source, vertex ? ShaderStage.Vertex : ShaderStage.Fragment);
            this.compiled = true;
            this.log = '';
        } catch (error) {
            if (!(error instanceof GlslError)) {
                throw error;
            }
            this.log = 'WebGpuGL: ' + error.message;
        }
    }
}

export class GlslProgram {
    readonly shaders = new Set<GlslShader>();
    readonly attributeBindings = new Map<string, number>();
    linked = false;
    log = '';
    deleted = false;
    private samplerBindings?: { unit: number; target: number }[];
    private revision = 0;
    private fragmentKey?: string;
    /** glUniform values for an immediate-mode fragment draw, stored in vec4 registers. */
    fragmentUniforms: Uint8Array<ArrayBuffer> | null = null;
    // The linked shader reads numeric uniforms from registers and resolves samplers to texture units.
    private whole: GlslLinked | null = null;
    private readonly registers = new Float32Array(PROGRAM_REGISTER_FLOATS);
    private readonly samplerUnits = new Map<string, number>();
    private indexed: TranslatedProgram | null | undefined;

    constructor(readonly handle: bigint) {
    }

    /** Whether the program has a vertex shader (it then runs on indexed draws). */
    hasVertexShader(): boolean {
        return this.whole !== null && !this.whole.immediate;
    }

    /** The program for indexed draws, for the sampler units its uniforms hold now. */
    indexedProgram(): TranslatedProgram | null {
        if (!this.hasVertexShader()) {
            throw new Error('WebGpuGL: indexed draw with a fragment-only GLSL program');
        }
        return this.translated();
    }

    /** OpenGL 2.0 draw-time sampler validation uses the texture units currently assigned by glUniform1i. */
    private translated(): TranslatedProgram | null {
        if (this.indexed === undefined) {
            this.indexed = this.whole?.program(this.samplerUnits, this.registers) ?? null;
        }
        return this.indexed;
    }

    /** OpenGL 2.0 glLinkProgram links the attached stages and resets the program's uniform values. */
    link(): void {
        this.linked = false;
        this.fragmentKey = undefined;
        this.fragmentUniforms = null;
        this.whole = null;
        this.indexed = undefined;
        this.samplerBindings = undefined;
        this.samplerUnits.clear();
        this.registers.fill(0);
        const shaders = [...this.shaders];
        const vertices = shaders.filter(s => s.type === E.GL_VERTEX_SHADER_ARB);
        const fragments = shaders.filter(s => s.type === E.GL_FRAGMENT_SHADER_ARB);
        if (!shaders.length || vertices.length > 1 || fragments.length > 1) {
            this.log = 'WebGpuGL: a program needs one vertex or fragment shader, or one of each';
            return;
        }
        if (shaders.some(s => s.parsed === null)) {
            this.log = 'WebGpuGL: a shader did not compile';
            return;
        }
        try {
            this.whole = new GlslLinked(vertices[0]?.parsed ?? null, fragments[0]?.parsed ?? null, this.attributeBindings);
            if (this.whole.immediate && this.whole.uniforms.some(u => !isSampler(u.kind))) {
                this.fragmentUniforms = new Uint8Array(this.registers.buffer, 0, this.whole.uniformRegisterCount * 16);
            }
            this.linked = true;
            this.log = '';
            this.revision++;
        } catch (error) {
            if (!(error instanceof GlslError)) {
                throw error;
            }
            this.log = 'WebGpuGL: ' + error.message;
        }
    }

    // OpenGL 2.0 glGetProgramiv active attribute/uniform counts and maximum name lengths.
    activeParameter(pname: number): number {
        if (pname === E.GL_ACTIVE_ATTRIBUTES || pname === E.GL_ACTIVE_ATTRIBUTE_MAX_LENGTH) {
            const names = this.whole?.attributeLocations;
            if (pname === E.GL_ACTIVE_ATTRIBUTES) {
                return names?.size ?? 0;
            }
            let max = 0;
            for (const name of names?.keys() ?? []) {
                max = Math.max(max, name.length + 1);
            }
            return max;
        }
        const uniforms = this.whole?.uniforms ?? [];
        if (pname === E.GL_ACTIVE_UNIFORMS) {
            return uniforms.length;
        }
        return uniforms.reduce((max, u) => Math.max(max, u.name.length + 1 + ('array' in u && u.array ? 3 : 0)), 0);
    }

    // OpenGL 2.0 glGetAttribLocation returns locations from the last successful link.
    attributeLocation(name: string): number {
        return this.whole?.attributeLocations.get(name) ?? -1;
    }

    uniformLocation(name: string): number {
        return this.whole?.uniformLocation(name) ?? -1;
    }

    setUniform(location: number, x: number, y = 0, z = 0, w = 0): void {
        const uniform = this.whole?.uniform(location);
        if (uniform === undefined) {
            return;
        }
        if (isSampler(uniform.kind)) {
            const unit = x | 0;
            if ((this.samplerUnits.get(uniform.name) ?? 0) !== unit) {
                this.samplerUnits.set(uniform.name, unit);
                this.indexed = undefined;
                this.samplerBindings = undefined;
                this.fragmentKey = undefined;
            }
            return;
        }
        const at = uniform.register * 4;
        this.registers[at] = x;
        this.registers[at + 1] = y;
        this.registers[at + 2] = z;
        this.registers[at + 3] = w;
    }

    // OpenGL 2.0 glUniform{1,2,3,4}fv ignores elements beyond the end of an array. The 742 lighting
    // shaders supply four vec4s even when the native call requests eight or more.
    setUniformVectors(location: number, width: number, count: number, values: Float32Array, offset: number): boolean {
        if (count < 0 || offset < 0) {
            return false;
        }
        const uniform = this.whole?.uniform(location);
        if (!uniform || width < 1 || width > 4 || uniform.kind !== width) {
            return false;
        }
        if (count > 1 && !uniform.array) {
            return false;
        }
        const elements = Math.min(count, uniform.size);
        if (elements * width > values.length - offset) {
            return false;
        }
        for (let i = 0; i < elements; i++, offset += width) {
            this.setUniform(location + i, values[offset], width > 1 ? values[offset + 1] : 0,
                width > 2 ? values[offset + 2] : 0, width > 3 ? values[offset + 3] : 0);
        }
        return true;
    }

    /**
     * glUniformMatrix{2,3,4}fv: `count` matrices of `columns` columns, column-major unless `transpose`.
     */
    setUniformMatrix(location: number, columns: number, count: number, transpose: boolean, value: Float32Array, offset: number): boolean {
        const uniform = this.whole?.uniform(location);
        if (uniform === undefined || uniform.type !== 'mat' + columns) {
            return false;
        }
        const n = Math.min(count, uniform.size);
        for (let m = 0; m < n; m++) {
            for (let c = 0; c < columns; c++) {
                const column = new Float32Array(4);
                for (let r = 0; r < columns; r++) {
                    column[r] = value[offset + m * columns * columns + (transpose ? r * columns + c : c * columns + r)];
                }
                this.registers.set(column, (uniform.register + m * columns + c) * 4);
            }
        }
        return true;
    }

    /** The texture unit and target each sampler reads, in location order (unset samplers read unit 0). */
    samplers(): { unit: number; target: number }[] {
        if (this.samplerBindings === undefined) {
            this.samplerBindings = [];
            if (this.whole?.immediate) {
                for (const u of this.whole.uniforms) {
                    if (isSampler(u.kind) && this.whole.uniformLocation(u.name) >= 0) {
                        this.samplerBindings.push({ unit: this.samplerUnits.get(u.name) ?? 0, target: SAMPLER_TARGETS[u.kind] });
                    }
                }
            }
        }
        return this.samplerBindings;
    }

    /** GL_ARB_shader_objects links the fragment code once. Its sampler units select the WGSL texture bindings. */
    key(): string {
        return this.fragmentKey ??= [this.handle, this.revision, ...this.samplers().map(s => s.unit)].join(':');
    }

    /**
     * The WGSL bindings and fragment body for the immediate renderer's template (which declares `v`, the varyings,
     * and `outColor`). Group 0 holds texture/sampler pairs and group 1 holds the draw's numeric uniforms.
     */
    fragmentShader(alphaTest: string): { bindings: string; body: string } {
        const program = this.translated();
        if (program?.fragment == null || !this.whole?.immediate) {
            throw new Error('WebGpuGL: draw without a valid fragment-only program');
        }
        let bindings = program.globals;
        if (this.fragmentUniforms !== null) {
            bindings += 'struct ImmediateUniforms { regs: array<vec4f, ' + this.whole.uniformRegisterCount + '>, }\n';
            bindings += '@group(1) @binding(0) var<uniform> u: ImmediateUniforms;\n';
        }
        for (const [unit, dimension] of program.fragment.samplers) {
            bindings += samplerBindings(unit, dimension);
        }
        return { bindings, body: program.fragment.body + alphaTest };
    }
}

import { GLX as E } from './GlEnums';
import { GlslError, GlslLinked, parseGlsl, UniformKind, uniformKind, type GlslShader as ParsedShader } from './gl/GlslTranslator';
import { ShaderStage, PROGRAM_REGISTER_FLOATS, type TranslatedProgram } from './TranslatedProgram';

// GL_ARB_shader_objects / GL_ARB_fragment_shader: GLSL shader and program objects. Host code, not a Java port.
//
// A program with a vertex shader runs on indexed draws, translated whole (GlslTranslator.ts), its uniforms in
// registers. A program of one fragment shader runs on the immediate-mode path by translating it to WGSL. It understands the small
// GLSL 1.10 subset the client's post-processing (GLBloomFilter, GLNormalMapGenerator) is written in: uniform floats
// and vectors, sampler2D, sampler2DRect, sampler3D and samplerCube, const globals, local float/vec declarations and
// assignments, texture2D / texture2DRect / texture3D / textureCube, gl_TexCoord[0..1] (s, t, r, 1) and gl_FragColor. A rectangle sampler takes normalized coordinates here, because the driver keeps
// rectangle textures as 2D textures whose texel coordinates the texture matrix already scales to 0..1, and without a
// vertex shader gl_TexCoord[n] is the fixed-function coordinate after that matrix. A shader neither path takes
// fails to compile, with a log, which the client takes as "no shader support" and falls back from.

type SamplerKind = UniformKind.Sampler2D | UniformKind.Sampler3D | UniformKind.SamplerCube;

interface Uniform {
    readonly name: string;
    readonly kind: UniformKind;
}

function isSampler(kind: UniformKind): kind is SamplerKind {
    return kind >= UniformKind.Sampler2D && kind <= UniformKind.SamplerCube;
}

// A sampler's texture target, WGSL texture type and GLSL lookup function. Rectangle textures are 2D textures here.
const SAMPLERS: Record<SamplerKind, { target: number; wgsl: string; lookup: RegExp }> = {
    [UniformKind.Sampler2D]: { target: E.GL_TEXTURE_2D, wgsl: 'texture_2d<f32>', lookup: /^texture2D(?:Rect)?$/ },
    [UniformKind.Sampler3D]: { target: E.GL_TEXTURE_3D, wgsl: 'texture_3d<f32>', lookup: /^texture3D$/ },
    [UniformKind.SamplerCube]: { target: E.GL_TEXTURE_CUBE_MAP, wgsl: 'texture_cube<f32>', lookup: /^textureCube$/ },
};

/** A fragment shader translated to the pieces of a WGSL fragment function. */
interface Translation {
    readonly uniforms: readonly Uniform[];
    readonly globals: string;
    readonly body: string;
}

const WGSL_TYPE: Record<string, string> = { float: 'f32', vec2: 'vec2f', vec3: 'vec3f', vec4: 'vec4f' };

class CompileError extends Error {
}

function translate(source: string): Translation {
    const uniforms: Uniform[] = [];
    let globals = '';
    // Comments and preprocessor lines (#extension GL_ARB_texture_rectangle : enable, #version 110).
    const text = source
        .replace(/\/\*[\s\S]*?\*\//g, ' ')
        .replace(/\/\/[^\n]*/g, ' ')
        .replace(/^\s*#[^\n]*$/gm, ' ');
    const main = /void\s+main\s*\(\s*(?:void)?\s*\)\s*\{([\s\S]*)\}\s*$/.exec(text);
    if (main === null) throw new CompileError('no main()');
    const declarations = text.slice(0, main.index);
    for (const raw of declarations.split(';')) {
        const statement = raw.trim();
        if (statement === '') continue;
        let m = /^uniform\s+(float|vec2|vec3|vec4|sampler2D|sampler2DRect|sampler3D|samplerCube)\s+(\w+)$/.exec(statement);
        if (m !== null) {
            uniforms.push({ name: m[2], kind: uniformKind(m[1]) });
            continue;
        }
        m = /^const\s+(float|vec2|vec3|vec4)\s+(\w+)\s*=\s*([\s\S]+)$/.exec(statement);
        if (m !== null) {
            globals += 'const ' + m[2] + ': ' + WGSL_TYPE[m[1]] + ' = ' + expression(m[3], uniforms) + ';\n';
            continue;
        }
        throw new CompileError('unsupported declaration: ' + statement);
    }
    let body = '';
    for (const raw of main[1].split(';')) {
        const statement = raw.trim();
        if (statement === '') continue;
        const m = /^(float|vec2|vec3|vec4)\s+(\w+)\s*=\s*([\s\S]+)$/.exec(statement);
        if (m !== null) {
            body += 'var ' + m[2] + ': ' + WGSL_TYPE[m[1]] + ' = ' + expression(m[3], uniforms) + ';\n';
            continue;
        }
        const assign = /^(\w+(?:\.\w+)?)\s*([+\-*/]?=)\s*([\s\S]+)$/.exec(statement);
        if (assign !== null) {
            const target = assign[1] === 'gl_FragColor' ? 'outColor' : assign[1];
            body += target + ' ' + assign[2] + ' ' + expression(assign[3], uniforms) + ';\n';
            continue;
        }
        throw new CompileError('unsupported statement: ' + statement);
    }
    if (!body.includes('outColor')) throw new CompileError('gl_FragColor is never written');
    return { uniforms, globals, body };
}

/** A GLSL expression of the subset as WGSL; uniforms become `u_<name>`, samplers `<name>` texture pairs. */
function expression(glsl: string, uniforms: readonly Uniform[]): string {
    if (/\b(if|for|while|discard|return|int|bool|mat[234]|texture1D|shadow\w*|gl_(?!TexCoord\b|FragColor\b)\w+)\b/.test(glsl)) {
        throw new CompileError('unsupported expression: ' + glsl);
    }
    let out = glsl.replace(/\b(texture2D(?:Rect)?|texture3D|textureCube)\s*\(\s*(\w+)\s*,/g, (_all, lookup: string, sampler: string) => {
        const uniform = uniforms.find(u => u.name === sampler);
        if (uniform === undefined || !isSampler(uniform.kind) || !SAMPLERS[uniform.kind].lookup.test(lookup)) {
            throw new CompileError(lookup + ' of ' + sampler);
        }
        return 'textureSample(t_' + sampler + ', s_' + sampler + ',';
    });
    out = out.replace(/\bgl_TexCoord\s*\[\s*([01])\s*\]/g, 'tc$1');
    if (/\bgl_TexCoord\b/.test(out)) throw new CompileError('texture coordinate set beyond 1');
    out = out.replace(/\bvec([234])\s*\(/g, 'vec$1f(');
    out = out.replace(/\bfloat\s*\(/g, 'f32(');
    out = out.replace(/(?<![.\w])(\w+)(?!\w)/g, (word: string) => (uniforms.some(u => u.name === word && !isSampler(u.kind)) ? 'u_' + word : word));
    return out;
}

export class GlslShader {
    source = '';
    compiled = false;
    log = '';
    /** The immediate path's translation (fragment shaders it understands). */
    translation: Translation | null = null;
    /** The parsed shader for programs with a vertex shader (GlslTranslator.ts). */
    parsed: ParsedShader | null = null;
    deleted = false;

    constructor(
        readonly handle: bigint,
        readonly type: number
    ) {
    }

    compile(): void {
        this.translation = null;
        this.parsed = null;
        this.compiled = false;
        const vertex = this.type === E.GL_VERTEX_SHADER_ARB;
        if (!vertex && this.type !== E.GL_FRAGMENT_SHADER_ARB) {
            this.log = 'WebGpuGL: shader type ' + this.type;
            return;
        }
        const errors: string[] = [];
        try {
            this.parsed = parseGlsl(this.source, vertex ? ShaderStage.Vertex : ShaderStage.Fragment);
        } catch (error) {
            if (!(error instanceof GlslError)) {
                throw error;
            }
            errors.push(error.message);
        }
        if (!vertex) {
            try {
                this.translation = translate(this.source);
            } catch (error) {
                if (!(error instanceof CompileError)) {
                    throw error;
                }
                errors.push(error.message);
            }
        }
        this.compiled = this.parsed !== null || this.translation !== null;
        this.log = this.compiled ? '' : 'WebGpuGL: ' + errors.join('; ');
    }
}

export class GlslProgram {
    readonly shaders = new Set<GlslShader>();
    readonly attributeBindings = new Map<string, number>();
    linked = false;
    log = '';
    deleted = false;
    private fragment: Translation | null = null;
    // Per uniform location: four floats (vectors) or a texture unit (samplers).
    private values = new Float32Array(0);
    private revision = 0;
    private fragmentKey?: string;
    /** glUniform values for an immediate-mode fragment draw, one vec4 per uniform location. */
    fragmentUniforms: Uint8Array<ArrayBuffer> | null = null;
    // A program with a vertex shader: linked whole, user uniforms in `registers`, samplers' units apart.
    private whole: GlslLinked | null = null;
    private readonly registers = new Float32Array(PROGRAM_REGISTER_FLOATS);
    private readonly samplerUnits = new Map<string, number>();
    private indexed: TranslatedProgram | null | undefined;

    constructor(readonly handle: bigint) {
    }

    /** Whether the program has a vertex shader (it then runs on indexed draws). */
    hasVertexShader(): boolean {
        return this.whole !== null;
    }

    /** The program for indexed draws, for the sampler units its uniforms hold now. */
    indexedProgram(): TranslatedProgram | null {
        if (this.whole === null) {
            throw new Error('WebGpuGL: indexed draw with a fragment-only GLSL program');
        }
        if (this.indexed === undefined) {
            this.indexed = this.whole.program(this.samplerUnits, this.registers);
        }
        return this.indexed;
    }

    link(): void {
        this.linked = false;
        this.fragment = null;
        this.fragmentKey = undefined;
        this.fragmentUniforms = null;
        this.whole = null;
        this.indexed = undefined;
        this.samplerUnits.clear();
        this.registers.fill(0);
        const shaders = [...this.shaders];
        const vertices = shaders.filter(s => s.type === E.GL_VERTEX_SHADER_ARB);
        if (vertices.length > 0) {
            const fragments = shaders.filter(s => s.type === E.GL_FRAGMENT_SHADER_ARB);
            if (vertices.length !== 1 || fragments.length > 1) {
                this.log = 'WebGpuGL: a program is at most one vertex and one fragment shader';
            } else if (shaders.some(s => s.parsed === null)) {
                this.log = 'WebGpuGL: a shader did not compile';
            } else {
                try {
                    this.whole = new GlslLinked(vertices[0].parsed!, fragments.length === 0 ? null : fragments[0].parsed, this.attributeBindings);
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
            return;
        }
        const fragments = shaders.filter(s => s.type === E.GL_FRAGMENT_SHADER_ARB);
        if ([...this.shaders].some(s => s.translation === null)) {
            this.log = 'WebGpuGL: a shader did not compile';
        } else if (fragments.length !== 1 || this.shaders.size !== 1) {
            this.log = 'WebGpuGL: a program is one fragment shader';
        } else {
            this.fragment = fragments[0].translation;
            this.values = new Float32Array(4 * (this.fragment?.uniforms.length ?? 0));
            if (this.fragment?.uniforms.some(u => !isSampler(u.kind))) {
                this.fragmentUniforms = new Uint8Array(this.values.buffer);
            }
            this.linked = this.fragment !== null;
            this.log = '';
            this.revision++;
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
        const uniforms = this.whole?.uniforms ?? this.fragment?.uniforms ?? [];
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
        if (this.whole !== null) {
            return this.whole.uniformLocation(name);
        }
        return this.fragment === null ? -1 : this.fragment.uniforms.findIndex(u => u.name === name);
    }

    setUniform(location: number, x: number, y = 0, z = 0, w = 0): void {
        if (this.whole !== null) {
            const uniform = this.whole.uniform(location);
            if (uniform === undefined) {
                return;
            }
            if (isSampler(uniform.kind)) {
                if (this.samplerUnits.get(uniform.name) !== (x | 0)) {
                    this.samplerUnits.set(uniform.name, x | 0);
                    this.indexed = undefined;
                }
                return;
            }
            this.registers.set([x, y, z, w], uniform.register * 4);
            return;
        }
        if (this.fragment === null || location < 0 || location >= this.fragment.uniforms.length) {
            return;
        }
        const v = this.values,
            at = location * 4;
        if (isSampler(this.fragment.uniforms[location].kind) && v[at] !== x) {
            this.fragmentKey = undefined;
        }
        v[at] = x;
        v[at + 1] = y;
        v[at + 2] = z;
        v[at + 3] = w;
    }

    // OpenGL 2.0 glUniform{1,2,3,4}fv ignores elements beyond the end of an array. The 742 lighting
    // shaders supply four vec4s even when the native call requests eight or more.
    setUniformVectors(location: number, width: number, count: number, values: Float32Array, offset: number): boolean {
        if (count < 0 || offset < 0) {
            return false;
        }
        const linkedUniform = this.whole?.uniform(location);
        const uniform = linkedUniform ?? this.fragment?.uniforms[location];
        if (!uniform || width < 1 || width > 4 || uniform.kind !== width) {
            return false;
        }
        if (count > 1 && !linkedUniform?.array) {
            return false;
        }
        const elements = Math.min(count, linkedUniform?.size ?? 1);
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
     * glUniformMatrix{2,3,4}fv: `count` matrices of `columns` columns, column-major unless `transpose`. Only a
     * program with a vertex shader has matrix uniforms; false otherwise.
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
        const samplers: { unit: number; target: number }[] = [];
        this.fragment?.uniforms.forEach((u, i) => {
            if (isSampler(u.kind)) {
                samplers.push({ unit: this.values[i * 4] | 0, target: SAMPLERS[u.kind].target });
            }
        });
        return samplers;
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
        const fragment = this.fragment;
        if (fragment === null) {
            throw new Error('WebGpuGL: draw with an unlinked GLSL program');
        }
        let bindings = fragment.globals;
        if (this.fragmentUniforms !== null) {
            bindings += '@group(1) @binding(0) var<uniform> glUniforms: array<vec4f, ' + fragment.uniforms.length + '>;\n';
        }
        let prelude = 'let tc0 = vec4f(v.uv0, v.uvR.x, 1.0);\nlet tc1 = vec4f(v.uv1, v.uvR.y, 1.0);\n';
        const bound = new Set<number>();
        fragment.uniforms.forEach((u, i) => {
            const at = i * 4;
            if (isSampler(u.kind)) {
                const unit = this.values[at] | 0;
                if (!bound.has(unit)) {
                    bound.add(unit);
                    bindings += '@group(0) @binding(' + 2 * unit + ') var texture' + unit + ': ' + SAMPLERS[u.kind].wgsl + ';\n';
                    bindings += '@group(0) @binding(' + (2 * unit + 1) + ') var sampler' + unit + ': sampler;\n';
                }
                return;
            }
            prelude += 'let u_' + u.name + ' = glUniforms[' + i + '].' + 'xyzw'.slice(0, u.kind) + ';\n';
        });
        // Sampler names resolve to their unit's texture and sampler.
        let body = fragment.body;
        for (const [i, u] of fragment.uniforms.entries()) {
            if (!isSampler(u.kind)) {
                continue;
            }
            const unit = this.values[i * 4] | 0;
            body = body.split('t_' + u.name + ',').join('texture' + unit + ',').split('s_' + u.name + ',').join('sampler' + unit + ',');
        }
        return { bindings, body: prelude + body + alphaTest };
    }
}

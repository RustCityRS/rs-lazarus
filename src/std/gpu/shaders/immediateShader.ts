// Copied by rs-lazarus from its std/src/gpu/shaders/immediateShader.ts into the RuneScape 2 (rev
// 631) client (built 2010-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E, GlUnsupported } from '../GlEnums';
import type { TexEnvState } from '../GlState';
import type { BaseFormat } from '../TextureObject';
import immediateSource from '../../wgsl/immediate.wgsl' with { type: 'text' };

export interface ImmediateStage {
    unit: number;
    format: BaseFormat;
    env: TexEnvState;
    dimension?: '2d' | '3d' | 'cube';
    // When true on unit 0 (2D), clamps UVs strictly inside v.uvBounds so GL_REPEAT / POT padding never bleeds.
    clampUv?: boolean;
}

const alphaOps: Record<number, string> = { [E.GL_LESS]: '<', [E.GL_EQUAL]: '==', [E.GL_LEQUAL]: '<=', [E.GL_GREATER]: '>', [E.GL_NOTEQUAL]: '!=', [E.GL_GEQUAL]: '>=' };

// The fixed-function alpha test on outColor.
function alphaTest(alphaFunc: number, alphaRef: number): string {
    return alphaFunc === E.GL_NEVER ? 'discard;' : alphaFunc === E.GL_ALWAYS ? '' : 'if (!(outColor.a ' + alphaOps[alphaFunc] + ' ' + literal(alphaRef) + ')) { discard; }';
}

/** The immediate-mode shader with a GLSL program's fragment stage (ShaderObjects.ts) in place of the combiners. */
export function glslImmediateShader(fragment: (alphaTest: string) => { bindings: string; body: string }, alphaFunc: number, alphaRef: number): string {
    const { bindings, body } = fragment(alphaTest(alphaFunc, alphaRef));
    return bindings + immediateSource.replace('/* @FRAGMENT_OPERATIONS */', body);
}

function literal(x: number): string {
    return Number.isFinite(x) ? String(x) + (Number.isInteger(x) ? '.0' : '') : '0.0';
}

function source(code: number, unit: number, env: TexEnvState, constant?: string): string {
    if (code === E.GL_TEXTURE) return 'tex' + unit;
    if (code === E.GL_PREVIOUS) return 'outColor';
    if (code === E.GL_PRIMARY_COLOR) return 'v.color';
    if (code === E.GL_CONSTANT) return constant ?? 'vec4f(' + Array.from(env.color, literal).join(',') + ')';
    if (code === E.GL_TEXTURE0 || code === E.GL_TEXTURE1) return 'tex' + (code - E.GL_TEXTURE0);
    throw new GlUnsupported('immediate texture source ' + code);
}

function combine(env: TexEnvState, unit: number, alpha: boolean, constant?: string): string {
    const op = alpha ? env.combineAlpha : env.combineRgb;
    const operands = alpha ? env.operandAlpha : env.operandRgb;
    const sources = alpha ? env.sourceAlpha : env.sourceRgb;
    function arg(i: number): string {
        const s = source(sources[i], unit, env, constant);
        const operand = operands[i];
        const a = operand === E.GL_SRC_ALPHA || operand === E.GL_ONE_MINUS_SRC_ALPHA;
        const value = alpha ? s + '.a' : a ? 'vec3f(' + s + '.a)' : s + '.rgb';
        return operand === E.GL_ONE_MINUS_SRC_COLOR || operand === E.GL_ONE_MINUS_SRC_ALPHA ? '(1.0 - ' + value + ')' : value;
    }
    let result: string;
    switch (op) {
        case E.GL_REPLACE:
            result = arg(0);
            break;
        case E.GL_MODULATE:
            result = arg(0) + ' * ' + arg(1);
            break;
        case E.GL_ADD:
            result = arg(0) + ' + ' + arg(1);
            break;
        case E.GL_ADD_SIGNED:
            result = arg(0) + ' + ' + arg(1) + ' - 0.5';
            break;
        case E.GL_SUBTRACT:
            result = arg(0) + ' - ' + arg(1);
            break;
        case E.GL_INTERPOLATE:
            result = 'mix(' + arg(1) + ',' + arg(0) + ',' + arg(2) + ')';
            break;
        default:
            throw new GlUnsupported('immediate texture combiner ' + op);
    }
    return '(' + result + ') * ' + literal(alpha ? env.alphaScale : env.rgbScale);
}

function stageCode({ unit, format, env }: ImmediateStage, floatingTarget: boolean, constant?: string): string {
    const t = 'tex' + unit;
    if (env.mode === E.GL_COMBINE) {
        const result = 'vec4f(' + combine(env, unit, false, constant) + ',' + combine(env, unit, true, constant) + ')';
        return 'outColor = ' + (floatingTarget ? result : 'saturate(' + result + ')') + ';';
    }
    const rgb = format === E.GL_ALPHA ? 'outColor.rgb' : env.mode === E.GL_REPLACE ? t + '.rgb' : env.mode === E.GL_ADD ? 'outColor.rgb + ' + t + '.rgb' : 'outColor.rgb * ' + t + '.rgb';
    const alpha = format === E.GL_LUMINANCE || format === E.GL_RGB ? 'outColor.a' : env.mode === E.GL_REPLACE ? t + '.a' : 'outColor.a * ' + t + '.a';
    if (env.mode === E.GL_ADD) {
        const result = 'vec4f(' + rgb + ',' + alpha + ')';
        return 'outColor = ' + (floatingTarget ? result : 'saturate(' + result + ')') + ';';
    }
    if (env.mode !== E.GL_REPLACE && env.mode !== E.GL_MODULATE) throw new GlUnsupported('immediate texture environment ' + env.mode);
    return 'outColor = vec4f(' + rgb + ',' + alpha + ');';
}

// The RGBA a texel of a base format reads as in GL.
export function expandFormat(raw: string, format: BaseFormat): string {
    if (format === E.GL_LUMINANCE_ALPHA) return 'vec4f(' + raw + '.rrr,' + raw + '.g)';
    if (format === E.GL_ALPHA) return 'vec4f(0.0,0.0,0.0,' + raw + '.r)';
    if (format === E.GL_LUMINANCE) return 'vec4f(' + raw + '.rrr,1.0)';
    if (format === E.GL_RGB) return 'vec4f(' + raw + '.rgb,1.0)';
    return raw;
}

export function fragmentOperations<T extends ImmediateStage>(
    stages: T[],
    alphaFunc: number,
    alphaRef: number,
    coordinate: (stage: T) => string,
    constantColor?: (unit: number) => string,
    floatingTarget = false
): { bindings: string; body: string; alpha: string } {
    let bindings = '',
        samples = '';
    for (const stage of stages) {
        const { unit, format, dimension = '2d', clampUv = false } = stage;
        bindings += '@group(0) @binding(' + 2 * unit + ') var texture' + unit + ': texture_' + dimension + '<f32>;\n';
        bindings += '@group(0) @binding(' + (2 * unit + 1) + ') var sampler' + unit + ': sampler;\n';
        if (clampUv && unit === 0 && dimension === '2d') {
            samples +=
                'let cHalf0 = vec2f(0.5) / vec2f(textureDimensions(texture0, 0));\n' +
                'let cMid0 = (v.uvBounds.xy + v.uvBounds.zw) * 0.5;\n' +
                'let cLo0 = min(v.uvBounds.xy + cHalf0, cMid0);\n' +
                'let cHi0 = max(v.uvBounds.zw - cHalf0, cMid0);\n' +
                // The unclamped coordinate's gradients: clamping must not change the mip level a minified quad samples.
                'let sample0 = textureSampleGrad(texture0, sampler0, clamp(' + coordinate(stage) + ', cLo0, cHi0), dpdx(' + coordinate(stage) + '), dpdy(' + coordinate(stage) + '));\n' +
                'let tex0 = ' + expandFormat('sample0', format) + ';\n';
        } else {
            const raw = 'sample' + unit;
            samples += 'let ' + raw + ' = textureSample(texture' + unit + ', sampler' + unit + ', ' + coordinate(stage) + ');\n';
            samples += 'let tex' + unit + ' = ' + expandFormat(raw, format) + ';\n';
        }
    }
    const alpha = alphaTest(alphaFunc, alphaRef);
    return { bindings, alpha, body: samples + stages.map(stage => stageCode(stage, floatingTarget, constantColor?.(stage.unit))).join('\n') + '\n' + alpha };
}

// A unit's texture coordinate in the immediate shader: (s, t), or (s, t, r) for 3D and cube map textures.
function immediateCoordinate(stage: ImmediateStage): string {
    const dimension = stage.dimension ?? '2d';
    return dimension === '2d' ? 'v.uv' + stage.unit : 'vec3f(v.uv' + stage.unit + ', v.uvR.' + (stage.unit === 0 ? 'x' : 'y') + ')';
}

// opaqueUi: an unblended draw into the UI layer, whose alpha must stay 1 so the composite covers the scene.
export function immediateShader(stages: ImmediateStage[], alphaFunc: number, alphaRef: number, floatingTarget = false, opaqueUi = false): string {
    const { bindings, body } = fragmentOperations(stages, alphaFunc, alphaRef, immediateCoordinate, undefined, floatingTarget);
    return bindings + immediateSource.replace('/* @FRAGMENT_OPERATIONS */', opaqueUi ? body + '\noutColor.a = 1.0;' : body);
}

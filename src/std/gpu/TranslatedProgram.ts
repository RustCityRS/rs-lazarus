// Copied by rs-lazarus from its std/src/gpu/TranslatedProgram.ts into the RuneScape 3 (rev 845)
// client (built 2015-06-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// A shader program the client supplies, translated to WGSL: a Direct3D vertex shader with an optional
// pixel shader (Direct3DShader.ts, jagdx), an ARB vertex program (ArbVertexProgram.ts) or a GLSL program
// with a vertex shader (GlslTranslator.ts). Indexed draws run it in place of fixed-function vertex
// processing (shaders/translatedIndexedShader.ts); without a fragment stage the fixed-function texture
// environment colours the fragment.
//
// Every program reads its parameters from `u.regs`, an array of vec4s after the indexed
// uniform block, which the program owns (`registers`) and refreshes from GL state before a draw (`pack`).
// The modelview and normal matrix come from the per-model transform (`t.modelview`, `t.normalMatrix`) and
// the projection from the block (`u.projection`), as for fixed-function draws.

import type GlState from './GlState';

export const PROGRAM_REGISTERS = 289;
export const PROGRAM_REGISTER_FLOATS = PROGRAM_REGISTERS * 4;

export const enum ShaderStage {
    Vertex,
    Fragment,
}

export const enum SamplerDimension {
    TwoD,
    Cube,
    ThreeD,
}

const SAMPLER_TEXTURE_TYPES: Record<SamplerDimension, string> = {
    [SamplerDimension.TwoD]: 'texture_2d<f32>',
    [SamplerDimension.Cube]: 'texture_cube<f32>',
    [SamplerDimension.ThreeD]: 'texture_3d<f32>',
};

/** The WebGPU texture and sampler bindings for a linked GLSL or Direct3D texture unit. */
export function samplerBindings(unit: number, dimension: SamplerDimension): string {
    return '@group(0) @binding(' + 2 * unit + ') var texture' + unit + ': ' + SAMPLER_TEXTURE_TYPES[dimension] + ';\n'
        + '@group(0) @binding(' + (2 * unit + 1) + ') var sampler' + unit + ': sampler;\n';
}

/** A vertex shader input: `let <name> = a<slot>` when the draw supplies that array, else the fallback. */
export interface ProgramInput {
    readonly name: string;
    readonly slot: number;
    readonly fallback: string;
}

export interface TranslatedVertex {
    /** GLSL user inputs, by WebGPU shader location to glVertexAttribPointer index. */
    readonly attributes?: ReadonlyMap<number, number>;
    readonly inputs: readonly ProgramInput[];
    /**
     * WGSL statements writing the vars `oPos`, `oD0`, `oD1` (colours), `oFog` (x), `oPts` and `oT0`..`oT7`, and
     * the program's own varyings (`vary_<name>`).
     */
    readonly body: string;
    /**
     * Direct3D conventions: clip z in [0, w], pixel centres half a pixel off GL's (u.regs[0].xy moves them),
     * oFog a fog factor, texture coordinates not divided by w, and each texture stage reading the coordinate
     * set its D3DTSS_TEXCOORDINDEX names. Otherwise GL's: clip z in [-w, w], oFog the fog coordinate the
     * fog mode turns into a factor, projective texture coordinates, texture unit n reading set n.
     */
    readonly direct3D: boolean;
}

export interface TranslatedFragment {
    /** WGSL statements that read `v` (the varyings) and assign `outColor`. */
    readonly body: string;
    /** Texture unit -> what it samples: bound as texture<unit> / sampler<unit>. */
    readonly samplers: ReadonlyMap<number, SamplerDimension>;
    /** Whether fixed-function fog still applies after it (Direct3D pixel shaders; GLSL fogs for itself). */
    readonly fixedFog: boolean;
}

export interface TranslatedProgram {
    /** Identifies the WGSL among pipelines. */
    readonly key: string;
    /** Module-scope WGSL the stages call. */
    readonly globals: string;
    readonly vertex: TranslatedVertex;
    readonly fragment: TranslatedFragment | null;
    /** Varyings beyond the fixed ones, by WGSL type (vec4f, f32, ...). */
    readonly varyings: readonly { readonly name: string; readonly type: string }[];
    /** The vec4 registers visible to this linked program, in WGSL binding order. */
    readonly registers: Float32Array;
    /** Whether the body reads t.normalMatrix. */
    readonly normalMatrix: boolean;
    /** Whether this draw uses a D3D screen-space sprite transform and samples ordinary 2D images. */
    screenSprite?(state: GlState): boolean;
    /** Refreshes the registers that mirror GL state, before a draw uploads them. */
    pack?(s: GlState): void;
}

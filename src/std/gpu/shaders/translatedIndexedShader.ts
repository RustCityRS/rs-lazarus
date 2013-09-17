// Copied by rs-lazarus from its std/src/gpu/shaders/translatedIndexedShader.ts into the RuneScape 3
// (rev 779) client (built 2013-09-17), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { GLX as E } from '../GlEnums';
import type GlState from '../GlState';
import { samplerBindings, type TranslatedProgram } from '../TranslatedProgram';
import { expandFormat, fragmentOperations } from './immediateShader';
import type { IndexedStage } from './indexedShader';

// An indexed draw under a translated program (TranslatedProgram.ts): the program's vertex stage, then its
// fragment stage or else the fixed-function texture environment, then fog and the alpha test.

/** The fog factor GL's fog mode makes of a fog coordinate `c` (a distance). */
function glFogFactor(s: GlState, c: string): string {
    if (s.fog.mode === E.GL_LINEAR) return '(u.fogParams.y - ' + c + ') / (u.fogParams.y - u.fogParams.x)';
    if (s.fog.mode === E.GL_EXP) return 'exp(-u.fogParams.z * ' + c + ')';
    return 'exp(-pow(u.fogParams.z * ' + c + ', 2.0))';
}

export function translatedIndexedShader(s: GlState, slots: number[], stages: IndexedStage[], program: TranslatedProgram, floatingTarget: boolean, opaqueUi = false): string {
    const d3d = program.vertex.direct3D;
    const alphaFunc = s.isEnabled(E.GL_ALPHA_TEST) ? s.alphaFunc : E.GL_ALWAYS;
    const fixed = fragmentOperations(
        stages,
        alphaFunc,
        s.alphaRef,
        stage => {
            const target = stage.target;
            if (d3d) {
                // Direct3D: the stage's coordinate set, not divided by w.
                const set = 'v.t' + (s.units[stage.unit].coordinateIndex & 7);
                return target === E.GL_TEXTURE_2D || target === E.GL_TEXTURE_1D ? set + '.xy' : set + '.xyz';
            }
            const set = 'v.t' + stage.unit;
            if (target === E.GL_TEXTURE_1D) return 'vec2f(' + set + '.x/' + set + '.w,0.5)';
            if (target === E.GL_TEXTURE_CUBE_MAP) return set + '.xyz';
            return set + (target === E.GL_TEXTURE_3D ? '.xyz/' : '.xy/') + set + '.w';
        },
        unit => 'u.envColors[' + unit + ']',
        floatingTarget
    );

    let bindings: string;
    let fragment: string;
    if (program.fragment !== null) {
        bindings = '';
        for (const [unit, dimension] of program.fragment.samplers) {
            // GL base internal formats and D3D9 A8/L8/A8L8 expand the stored WebGPU channels on every shader sample.
            const format = stages.find(stage => stage.unit === unit)?.format ?? E.GL_RGBA;
            bindings += 'fn sampleColor' + unit + '(raw: vec4f) -> vec4f { return ' + expandFormat('raw', format) + '; }\n';
            bindings += samplerBindings(unit, dimension);
        }
        fragment = program.fragment.body + fixed.alpha + '\n';
    } else {
        bindings = fixed.bindings;
        fragment = fixed.body + '\n';
    }
    if (s.isEnabled(E.GL_FOG) && (program.fragment === null || program.fragment.fixedFog)) {
        // Direct3D's oFog is the factor; GL's fog coordinate is a distance (taken unsigned, as drivers do).
        const factor = d3d ? 'v.fog' : glFogFactor(s, 'abs(v.fog)');
        fragment += 'outColor = vec4f(mix(u.fogColor.rgb, outColor.rgb, saturate(' + factor + ')), outColor.a);\n';
    }

    // An unblended write to the RGB window covers the destination even when the shader outputs zero alpha.
    if (opaqueUi) fragment += 'outColor.a = 1.0;\n';

    let inputs = '';
    for (const input of program.vertex.inputs) {
        inputs += 'let ' + input.name + ' = ' + (input.slot >= 0 && slots.includes(input.slot) ? 'a' + input.slot : input.fallback) + ';\n';
    }
    const args = slots.map(slot => '@location(' + slot + ') a' + slot + ': vec4f').join(', ');
    let varyingFields = '';
    let varyingVars = '';
    let varyingOut = '';
    program.varyings.forEach((varying, i) => {
        varyingFields += '@location(' + (11 + i) + ') vary_' + varying.name + ': ' + varying.type + ',\n';
        varyingVars += 'var vary_' + varying.name + ': ' + varying.type + ';\n';
        varyingOut += 'out.vary_' + varying.name + ' = vary_' + varying.name + ';\n';
    });
    let outputs = '';
    for (let n = 0; n < 8; n++) outputs += 'out.t' + n + ' = oT' + n + ';\n';
    const position = d3d
        ? // Direct3D 9 samples pixels at their integer coordinates, GL and WebGPU half a pixel on: u.regs[0]
          // moves the clip position half a pixel of the Direct3D viewport. Clip z is Direct3D's [0, w], WebGPU's.
          'let clip = vec4f(oPos.xy + oPos.w * u.regs[0].xy, oPos.z, oPos.w);\nout.position = vec4f(clip.xy * u.viewport.xy + clip.w * u.viewport.zw, clip.z, clip.w);\n'
        : 'out.position = vec4f(oPos.xy * u.viewport.xy + oPos.w * u.viewport.zw, (' + (s.depthNear > s.depthFar ? '-' : '') + 'oPos.z + oPos.w) * 0.5, oPos.w);\n';

    return (
        bindings +
        program.globals +
        `
struct Uniforms {
    modelview: mat4x4f, projection: mat4x4f, normalMatrix: mat4x4f,
    textureMatrices: array<mat4x4f,3>, viewport: vec4f, currentColor: vec4f, currentNormal: vec4f,
    materialAmbient: vec4f, materialDiffuse: vec4f, emission: vec4f, sceneAmbient: vec4f,
    fogColor: vec4f, fogParams: vec4f, currentTex: array<vec4f,3>, planes: array<vec4f,12>,
    envColors: array<vec4f,3>,
    regs: array<vec4f,${program.registers.length / 4}>,
}

@group(1) @binding(0) var<uniform> u: Uniforms;

${d3d ? '' : `struct Transform {
    modelview: mat4x4f, normalMatrix: mat4x4f,
}

@group(1) @binding(1) var<uniform> t: Transform;`}

struct Varying {
    @builtin(position) position: vec4f, @location(0) color: vec4f, @location(1) fog: f32,
    @location(2) t0: vec4f, @location(3) t1: vec4f, @location(4) t2: vec4f, @location(5) t3: vec4f,
    @location(6) t4: vec4f, @location(7) t5: vec4f, @location(8) t6: vec4f, @location(9) t7: vec4f,
    @location(10) specular: vec4f,
${varyingFields}}
` +
        '@vertex fn vertex(' + args + ') -> Varying {\n' +
        inputs +
        'var oPos = vec4f(0.0, 0.0, 0.0, 1.0);\nvar oFog = vec4f(' + (d3d ? '1.0' : '0.0') + ');\nvar oPts = vec4f(1.0);\nvar oD0 = vec4f(1.0);\nvar oD1 = vec4f(0.0);\n' +
        'var oT0 = vec4f(0.0, 0.0, 0.0, 1.0);\nvar oT1 = oT0;\nvar oT2 = oT0;\nvar oT3 = oT0;\nvar oT4 = oT0;\nvar oT5 = oT0;\nvar oT6 = oT0;\nvar oT7 = oT0;\n' +
        varyingVars +
        program.vertex.body +
        'var out: Varying;\n' +
        position +
        'out.color = saturate(oD0);\nout.specular = saturate(oD1);\nout.fog = ' + (d3d ? 'saturate(oFog.x)' : 'oFog.x') + ';\n' +
        outputs +
        varyingOut +
        'return out;\n}\n' +
        '@fragment fn fragment(v: Varying) -> @location(0) vec4f {\nvar outColor = v.color;\n' +
        fragment +
        'return outColor;\n}\n'
    );
}

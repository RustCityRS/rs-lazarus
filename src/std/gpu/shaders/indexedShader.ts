// Copied by rs-lazarus from its std/src/gpu/shaders/indexedShader.ts into the RuneScape 2 (rev 567)
// client (built 2009-10-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E, GlUnsupported } from '../GlEnums';
import type GlState from '../GlState';
import type { TranslatedProgram } from '../TranslatedProgram';
import { fragmentOperations, type ImmediateStage } from './immediateShader';
import { translatedIndexedShader } from './translatedIndexedShader';
import indexedSource from '../../wgsl/indexed.wgsl' with { type: 'text' };
import lightingSource from '../../wgsl/indexedLighting.wgsl' with { type: 'text' };

export interface IndexedStage extends ImmediateStage {
    target: number;
}

// Two mat4s per model. The complete uniform binding fits the 16 KiB WebGPU compatibility limit.
export const MODEL_TRANSFORMS_PER_PAGE = 128;

// OpenGL compatibility vertex processing. Light positions and eye planes have already been transformed
// by the modelview at glLightfv/glTexGenfv time. Vertex array inputs expand to (x, y, 0, 1) as in GL.
// Under a shader program the program's stages run instead (translatedIndexedShader).
// `opaqueUi`: an unblended draw into the supersampled window's UI layer, which composites by alpha: it writes alpha 1.
export function indexedShader(s: GlState, slots: number[], stages: IndexedStage[], program: TranslatedProgram | null = null, floatingTarget = false, opaqueUi = false): string {
    if (program !== null) return translatedIndexedShader(s, slots, stages, program, floatingTarget, opaqueUi);
    const input = (slot: number, fallback: string) => (slots.includes(slot) ? 'a' + slot : fallback);
    const args = slots.map(slot => '@location(' + slot + ') a' + slot + ':vec4f').join(',');
    const { bindings, body } = fragmentOperations(
        stages,
        s.isEnabled(E.GL_ALPHA_TEST) ? s.alphaFunc : E.GL_ALWAYS,
        s.alphaRef,
        stage => {
            const uv = 'v.uv' + stage.unit;
            const target = stage.target;
            if (target === E.GL_TEXTURE_1D) return 'vec2f(' + uv + '.x/' + uv + '.w,0.5)';
            if (target === E.GL_TEXTURE_CUBE_MAP) return uv + '.xyz';
            return uv + (target === E.GL_TEXTURE_3D ? '.xyz/' : '.xy/') + uv + '.w';
        },
        unit => 'u.envColors[' + unit + ']',
        floatingTarget
    );
    const tracked = s.isEnabled(E.GL_COLOR_MATERIAL) && s.colorMaterialFace !== E.GL_BACK;
    let texgen = '';
    for (const { unit } of stages) {
        const index = s.units[unit].coordinateIndex;
        texgen += 'var tex' + unit + ' = vertexTexCoord(' + input(3 + index, 'u.currentTex[' + index + ']') + ');\n';
        for (let coord = 0; coord < 4; coord++) {
            if (!s.units[unit].genEnabled[coord]) continue;
            const mode = s.units[unit].gen[coord].mode;
            const plane = 'u.planes[' + (unit * 4 + coord) + ']';
            const c = 'xyzw'[coord];
            let expression: string;
            if (mode === E.GL_OBJECT_LINEAR) expression = 'dot(pos,' + plane + ')';
            else if (mode === E.GL_EYE_LINEAR) expression = 'dot(eye,' + plane + ')';
            else if (mode === E.GL_NORMAL_MAP && coord < 3) expression = 'normal.' + c;
            else if (mode === E.GL_REFLECTION_MAP && coord < 3) expression = 'reflect(normalize(eye.xyz), normal).' + c;
            else throw new GlUnsupported('indexed texgen mode ' + mode + ' coordinate ' + coord);
            texgen += 'tex' + unit + '.' + c + ' = ' + expression + ';\n';
        }
        texgen += 'out.uv' + unit + ' = u.textureMatrices[' + unit + '] * tex' + unit + ';\n';
    }
    let fog = '';
    if (s.isEnabled(E.GL_FOG)) {
        const factor = s.fog.mode === E.GL_LINEAR ? '(u.fogParams.y - abs(v.eyeZ)) / (u.fogParams.y - u.fogParams.x)' : s.fog.mode === E.GL_EXP ? 'exp(-u.fogParams.z * abs(v.eyeZ))' : 'exp(-pow(u.fogParams.z * abs(v.eyeZ), 2.0))';
        fog = 'outColor = vec4f(mix(u.fogColor.rgb, outColor.rgb, saturate(' + factor + ')), outColor.a);';
    }
    const lit = s.isEnabled(E.GL_LIGHTING);
    const parts: Record<string, string> = {
        '@TRANSFORM_COUNT': String(MODEL_TRANSFORMS_PER_PAGE),
        '@UNIFORM_FIELDS': lit ? 'lights: array<Light,8>' : '',
        '@VARYINGS': stages.map(t => '@location(' + (2 + t.unit) + ') uv' + t.unit + ': vec4f').join(','),
        '@VERTEX_INPUTS': args,
        '@CAMERA_TRANSFORM': '',
        '@VIEW_POSITION': 'eye',
        '@DEPTH_SIGN': s.depthNear > s.depthFar ? '-' : '',
        '@NORMAL_INPUT': input(2, 'u.currentNormal'),
        '@COLOR_INPUT': input(1, 'u.currentColor'),
        '@LIGHTING': lit ? lightingSource.replace('/* @AMBIENT */', tracked ? 'primary' : 'u.materialAmbient').replace('/* @DIFFUSE */', tracked ? 'primary' : 'u.materialDiffuse') : '',
        '@TEXGEN': texgen,
        '@FRAGMENT_OPERATIONS': opaqueUi ? body + '\noutColor.a = 1.0;' : body,
        '@FOG': fog
    };
    return bindings + indexedSource.replace(/\/\*\s*(@[A-Z_]+)\s*\*\//g, (_, name: string) => parts[name]);
}

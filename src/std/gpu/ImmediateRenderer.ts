// Copied by rs-lazarus from its std/src/gpu/ImmediateRenderer.ts into the RuneScape 2 (rev 732)
// client (built 2012-08-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../jvm';
import { GLX as E, GlUnsupported } from './GlEnums';
import GlState, { ServerFlag, transformPoint } from './GlState';
import { type default as GpuDevice, COLOR_FORMAT, DEPTH_FORMAT } from './GpuDevice';
import { glBoxToRect, glLogicalBoxToRect } from './SurfaceTargets';
import TextureBindingCache from './TextureBindingCache';
import type { TextureObject } from './TextureObject';
import type { default as WebGpuGL, WebGpuGLHost } from './WebGpuGL';
import { glslImmediateShader, immediateShader, type ImmediateStage } from './shaders/immediateShader';


// Compact representation of a pure immediate-mode display list (glBegin + glTexCoord2f/glVertex* + glEnd).
export interface FastImmediateList {
    readonly mode: number;
    readonly vertexCount: number;
    readonly hasTexCoord: boolean;
    readonly allTexCoords: boolean;
    readonly lastS: number;
    readonly lastT: number;
    // 5 floats per vertex: [x, y, z, s, t]
    readonly vertices: Float32Array;
    readonly hasVertexTex: Uint8Array;
}

// Per vertex: position (4), colour (4), uv0 (2), uv1 (2), uv bounds for clampUv (4), r of units 0 and 1 (2).
const STRIDE = 18;
const SOLID_STRIDE = 8; // clip position and RGBA, both float32x4
const ATTRIBUTES: GPUVertexAttribute[] = [
    { shaderLocation: 0, offset: 0, format: 'float32x4' },
    { shaderLocation: 1, offset: 16, format: 'float32x4' },
    { shaderLocation: 2, offset: 32, format: 'float32x2' },
    { shaderLocation: 3, offset: 40, format: 'float32x2' },
    { shaderLocation: 4, offset: 48, format: 'float32x4' },
    { shaderLocation: 5, offset: 64, format: 'float32x2' }
];
const SOLID_ATTRIBUTES = ATTRIBUTES.slice(0, 2);
const CHUNK_SIZE = 1024 * 1024;

/** Whether `mode` draws four vertices as one quadrilateral (a sprite). */
function triangles4(mode: number): boolean {
    return mode === E.GL_QUADS || mode === E.GL_TRIANGLE_FAN || mode === E.GL_TRIANGLE_STRIP;
}

/**
 * Whether a sprite's first edge (vertices 0 to 1, a side whether drawn as a quad, a fan or a strip) runs off the axes in
 * clip space: the sprite is drawn rotated.
 */
function rotatedQuad(input: Float32Array): boolean {
    const dx = input[STRIDE] / input[STRIDE + 3] - input[0] / input[3];
    const dy = input[STRIDE + 1] / input[STRIDE + 3] - input[1] / input[3];
    return Math.abs(dx) > 1e-6 && Math.abs(dy) > 1e-6;
}
export const blendFactors: Record<number, GPUBlendFactor> = {
    [E.GL_CONSTANT_COLOR]: 'constant',
    [E.GL_ONE_MINUS_CONSTANT_COLOR]: 'one-minus-constant',
    [E.GL_CONSTANT_ALPHA]: 'constant',
    [E.GL_ONE_MINUS_CONSTANT_ALPHA]: 'one-minus-constant',
    [E.GL_ZERO]: 'zero',
    [E.GL_ONE]: 'one',
    [E.GL_SRC_COLOR]: 'src',
    [E.GL_ONE_MINUS_SRC_COLOR]: 'one-minus-src',
    [E.GL_DST_COLOR]: 'dst',
    [E.GL_ONE_MINUS_DST_COLOR]: 'one-minus-dst',
    [E.GL_SRC_ALPHA]: 'src-alpha',
    [E.GL_ONE_MINUS_SRC_ALPHA]: 'one-minus-src-alpha',
    [E.GL_DST_ALPHA]: 'dst-alpha',
    [E.GL_ONE_MINUS_DST_ALPHA]: 'one-minus-dst-alpha',
    [E.GL_SRC_ALPHA_SATURATE]: 'src-alpha-saturated'
};
export const depthComparisons: GPUCompareFunction[] = ['never', 'less', 'equal', 'less-equal', 'greater', 'not-equal', 'greater-equal', 'always'];

type PipelineField = number | boolean | string | undefined;

interface PipelineState {
    pipeline: GPURenderPipeline;
    textureLayout: GPUBindGroupLayout | null;
    uniformLayout?: GPUBindGroupLayout;
    uniformGroups?: WeakMap<GPUBuffer, GPUBindGroup>;
}

const QUAD_ORDER = [0, 1, 2, 0, 2, 3] as const;

/** GL immediate vertices latch the current colour and coordinates, including when played from a display list. */
export default class ImmediateRenderer {
    private readonly clipRect = { x: 0, y: 0, width: 0, height: 0 };
    private mode: number | null = null;
    private vertices = new Float32Array(6 * STRIDE);
    private quadBytes = new Uint8Array(this.vertices.buffer, 0, 6 * STRIDE * 4);
    private vertexCount = 0;
    private readonly point = Float64Array.of(0, 0, 0, 1);
    private readonly transformed = new Float32Array(4);
    private readonly eyePosition = new Float32Array(4);
    private readonly generatedCoord = new Float32Array(4);
    private readonly outline = new Float32Array(8 * STRIDE);
    private readonly outlineBytes = Array.from({ length: 9 }, (_, count) => new Uint8Array(this.outline.buffer, 0, count * STRIDE * 4));
    private readonly solidBytes = Array.from({ length: 9 }, (_, count) => new Uint8Array(this.outline.buffer, 0, count * SOLID_STRIDE * 4));
    private readonly stages: ImmediateStage[] = [];
    private readonly stageSlots: (ImmediateStage | undefined)[] = [];
    private readonly samplerTargets: number[] = [];
    private readonly resources: (GPUTexture | GPUSampler | undefined)[] = [];
    private readonly signature: PipelineField[] = [];
    /** Per texture unit, the signature key of its texture (format + dimension), kept while they stay the same. */
    private readonly unitKeys: string[] = ['', ''];
    private readonly unitFormats: unknown[] = [undefined, undefined];
    private readonly unitDimensions: (string | undefined)[] = [undefined, undefined];
    /** Recently used pipelines with their signatures, most recent first: text and sprites alternate. */
    private readonly recentSignatures: PipelineField[][] = [[], [], [], []];
    private readonly recentPipelines: (PipelineState | undefined)[] = [undefined, undefined, undefined, undefined];
    private uploadOffset = 0;
    private pipelines = new Map<string, PipelineState>();
    // Explicit bind group layouts by texture-unit mask, so pipelines with the same units share bind groups.
    private textureLayouts = new Map<string, GPUBindGroupLayout>();
    private readonly bindings = new TextureBindingCache();
    private chunks: GPUBuffer[] = [];
    private epoch = -1;
    private chunk = 0;
    private offset = 0;
    /**
     * The units (bit per unit) whose texture coordinates this primitive's vertices compute: those with a texture
     * target enabled, or both when a GLSL program samples whatever is bound. The others draw no stage.
     */
    private coordMask = 3;
    private fixedTextureCoordinates = true;
    /** drawSolid's primitive: no texture stages and no GLSL program, whatever the units and program say. */
    private untextured = false;

    isIdle(): boolean {
        return this.mode === null;
    }

    clearTextureMru(): void {
        this.bindings.clearMru();
    }

    replayFast(gl: WebGpuGL, host: WebGpuGLHost | null, list: FastImmediateList): void {
        const state = gl.state;
        this.mode = list.mode;
        this.vertexCount = 0;
        this.coordMask = 3;
        this.fixedTextureCoordinates = gl.glslProgram === null;
        const count = list.vertexCount;
        const verts = list.vertices;
        const unit0Coord = state.units[0].texCoord;
        if (list.allTexCoords) {
            for (let i = 0; i < count; i++) {
                const base = i * 5;
                unit0Coord[0] = verts[base + 3];
                unit0Coord[1] = verts[base + 4];
                unit0Coord[2] = 0;
                unit0Coord[3] = 1;
                this.vertex(verts[base], verts[base + 1], state, verts[base + 2]);
            }
        } else {
            const flags = list.hasVertexTex;
            for (let i = 0; i < count; i++) {
                const base = i * 5;
                if (flags[i] !== 0) {
                    unit0Coord[0] = verts[base + 3];
                    unit0Coord[1] = verts[base + 4];
                    unit0Coord[2] = 0;
                    unit0Coord[3] = 1;
                }
                this.vertex(verts[base], verts[base + 1], state, verts[base + 2]);
            }
        }
        if (list.hasTexCoord) {
            unit0Coord[0] = list.lastS;
            unit0Coord[1] = list.lastT;
            unit0Coord[2] = 0;
            unit0Coord[3] = 1;
            state.uniformRevision++;
        }
        this.end(gl, host);
    }

    /** glBegin latches the texture enables and program at execution, including during display-list replay. */
    begin(mode: number, gl: WebGpuGL): void {
        const state = gl.state;
        if (this.mode !== null) {
            state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.mode = mode;
        this.vertexCount = 0;
        this.fixedTextureCoordinates = gl.glslProgram === null;
        const units = state.units;
        this.coordMask = this.fixedTextureCoordinates
            ? (units[0].targetEnabled.selected !== 0 ? 1 : 0) | (units.length > 1 && units[1].targetEnabled.selected !== 0 ? 2 : 0)
            : 3;
    }

    /**
     * Untextured primitives whose `count` vertices are already in GL clip space (x, y, z, w each in `clip`), all of
     * `colour` (RGBA, 0 to 1): jagdx's solid fills and lines. They draw as glBegin/glEnd would with texturing off,
     * so successive ones share a pipeline and DrawPass joins them into one draw.
     */
    drawSolid(gl: WebGpuGL, host: WebGpuGLHost, mode: number, clip: Float64Array, count: number, colour: Float32Array): void {
        if (this.mode !== null) {
            throw new GlUnsupported('solid draw inside glBegin');
        }
        if (count * STRIDE > this.vertices.length) {
            let size = this.vertices.length;
            while (size < count * STRIDE) {
                size *= 2;
            }
            this.vertices = new Float32Array(size);
            this.quadBytes = new Uint8Array(this.vertices.buffer, 0, 6 * STRIDE * 4);
        }
        const out = this.vertices;
        const r = colour[0],
            g = colour[1],
            b = colour[2],
            a = colour[3];
        for (let i = 0; i < count; i++) {
            const o = i * STRIDE;
            const c = i * 4;
            out[o] = clip[c];
            out[o + 1] = clip[c + 1];
            out[o + 2] = clip[c + 2];
            out[o + 3] = clip[c + 3];
            out[o + 4] = r;
            out[o + 5] = g;
            out[o + 6] = b;
            out[o + 7] = a;
            for (let k = 8; k < STRIDE; k++) {
                out[o + k] = 0;
            }
        }
        this.mode = mode;
        this.vertexCount = count;
        this.untextured = true;
        try {
            this.end(gl, host);
        } finally {
            this.untextured = false;
        }
    }

    vertex(x: number, y: number, state: GlState, z = 0): void {
        if (this.mode === null) {
            return;
        } // glVertex outside a primitive has unspecified output; no primitives form.
        this.point[0] = x;
        this.point[1] = y;
        this.point[2] = z;
        const pos = this.transformed;
        transformPoint(state.modelview, this.point, this.eyePosition);
        transformPoint(state.projection, this.eyePosition, pos);
        const offset = this.vertexCount++ * STRIDE;
        if (offset === this.vertices.length) {
            const expanded = new Float32Array(this.vertices.length * 2);
            expanded.set(this.vertices);
            this.vertices = expanded;
            this.quadBytes = new Uint8Array(expanded.buffer, 0, 6 * STRIDE * 4);
        }
        const out = this.vertices;
        const color = state.currentColor;
        out[offset] = pos[0];
        out[offset + 1] = pos[1];
        out[offset + 2] = pos[2];
        out[offset + 3] = pos[3];
        out[offset + 4] = color[0];
        out[offset + 5] = color[1];
        out[offset + 6] = color[2];
        out[offset + 7] = color[3];
        for (let unit = 0; unit < 2; unit++) {
            const at = offset + 8 + unit * 2;
            const atR = offset + 16 + unit;
            if ((this.coordMask & (1 << unit)) === 0) {
                // No stage reads this unit's coordinates (GLToolkit's fills and lines): skip its texgen and matrix.
                out[at] = out[at + 1] = out[atR] = 0;
            } else if (unit < state.units.length) {
                const textureUnit = state.units[unit];
                let coord = textureUnit.texCoord;
                const enabled = textureUnit.genEnabled;
                if (textureUnit.targetEnabled.selected !== 0 && (enabled[0] || enabled[1] || enabled[2] || enabled[3])) {
                    const generated = this.generatedCoord;
                    generated.set(coord);
                    for (let axis = 0; axis < 4; axis++) {
                        if (!enabled[axis]) {
                            continue;
                        }
                        const gen = textureUnit.gen[axis];
                        const eye = gen.mode === E.GL_EYE_LINEAR;
                        if (!eye && gen.mode !== E.GL_OBJECT_LINEAR) {
                            throw new GlUnsupported('immediate texgen mode ' + gen.mode);
                        }
                        const point = eye ? this.eyePosition : this.point;
                        const plane = eye ? gen.eyePlane : gen.objectPlane;
                        generated[axis] = plane[0] * point[0] + plane[1] * point[1] + plane[2] * point[2] + plane[3] * point[3];
                    }
                    coord = generated;
                }
                if (textureUnit.textureMatrixIsIdentity && coord[2] === 0 && coord[3] === 1 && Number.isFinite(coord[0] + coord[1]) && (!this.fixedTextureCoordinates || state.rectangleTexture(unit) === null)) {
                    // Identity's last term adds +0, including when a GL coordinate is -0.
                    out[at] = coord[0] + 0;
                    out[at + 1] = coord[1] + 0;
                    out[atR] = 0;
                } else {
                    // texture2DRect consumes texel coordinates and normalizes them at the shader lookup.
                    const matrix = this.fixedTextureCoordinates ? state.fixedTextureMatrix(unit) : state.textureMatrix(unit);
                    const uv = transformPoint(matrix, coord, pos);
                    out[at] = uv[0] / uv[3];
                    out[at + 1] = uv[1] / uv[3];
                    out[atR] = uv[2] / uv[3];
                }
            } else {
                out[at] = out[at + 1] = out[atR] = 0;
            }
        }
    }

    end(gl: WebGpuGL, host: WebGpuGLHost | null): void {
        const mode = this.mode;
        if (mode === null) {
            gl.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.mode = null;
        const vertices = this.vertexCount;
        const quads = mode === E.GL_QUADS;
        const triList = mode === E.GL_TRIANGLES;
        if (vertices < (quads ? 4 : mode === E.GL_TRIANGLE_FAN || triList ? 3 : 2)) {
            return;
        }
        if (host === null) {
            throw new Error('WebGpuGL: immediate draw requires a drawable');
        }
        const state = gl.state,
            targets = host.targets(),
            gpu = host.gpu,
            flags = state.enabled.mask;
        const viewport = state.viewport,
            vx = viewport[0],
            vy = viewport[1],
            vw = viewport[2],
            vh = viewport[3];
        const sc = state.scissor;
        let x0 = vx,
            y0 = vy,
            x1 = vx + vw,
            y1 = vy + vh;
        if ((flags & ServerFlag.Scissor) !== 0) {
            x0 = Math.max(x0, sc[0]);
            y0 = Math.max(y0, sc[1]);
            x1 = Math.min(x1, sc[0] + sc[2]);
            y1 = Math.min(y1, sc[1] + sc[3]);
        }
        const alpha = (flags & ServerFlag.Alpha) !== 0 ? state.alphaFunc : E.GL_ALWAYS;
        const blending = (flags & ServerFlag.Blend) !== 0;
        const depthTest = (flags & ServerFlag.Depth) !== 0;
        // Supersampled window: 2D drawing without depth goes to the logical-resolution UI layer, which composites
        // premultiplied, so only unblended or standard alpha-blended draws can use it.
        const standardBlend = !blending || (state.blendSrc === E.GL_SRC_ALPHA && state.blendDst === E.GL_ONE_MINUS_SRC_ALPHA && state.blendOp === 'add' && (!state.separateAlpha || targets.alphaBits === 0));
        // A GLSL program samples the texture of each unit its samplers name (of the sampler's target), enabled or not.
        const program = this.untextured ? null : gl.glslProgram;
        const uniforms = program?.fragmentUniforms;
        // A GLSL program's output (bloom's composite) is not premultiplied UI: it goes to the back buffer. So does a
        // sprite drawn rotated (linearly magnified, its edges off the axes: the minimap, the compass), resampled at
        // display resolution rather than at the window's and then upscaled. Scaled ones stay in the layer: the
        // minimap's scenery is drawn scaled into the window and read back one pixel per GL pixel.
        const alphaToCoverage = state.alphaToCoverageEnabled(targets.sampleCount);
        const useUiLayer =
            !alphaToCoverage &&
            !depthTest &&
            standardBlend &&
            (state.colorMask === 15 || (state.colorMask === 7 && targets.alphaBits === 0)) &&
            program === null &&
            !(vertices === 4 && triangles4(mode) && state.linearlyMagnified(0) && rotatedQuad(this.vertices)) &&
            (targets.scaleX > 1.001 || targets.scaleY > 1.001);
        const rect = useUiLayer
            ? glBoxToRect(x0, y0, x1 - x0, y1 - y0, targets.logicalWidth, targets.logicalHeight, this.clipRect, targets.bottomUp)
            : glLogicalBoxToRect(x0, y0, x1 - x0, y1 - y0, targets.scaleX, targets.scaleY, targets.width, targets.height, this.clipRect, targets.bottomUp);
        if (!rect) {
            return;
        }
        const { x: clipX, y: clipY, width: clipWidth, height: clipHeight } = rect;
        const triangles = quads || mode === E.GL_TRIANGLE_FAN || triList;
        const cull = triangles && (flags & ServerFlag.Cull) !== 0;
        if (cull && state.cullFaceMode === E.GL_FRONT_AND_BACK) {
            return;
        }
        const cullMode: GPUCullMode = cull ? (state.cullFaceMode === E.GL_BACK ? 'back' : 'front') : 'none';
        const stages = this.stages,
            resources = this.resources,
            signature = this.signature;
        let stageCount = 0;
        // Slots 11/12 describe unit 0; 13/14 describe unit 1. Absent texture units have no shader stage.
        signature[11] = signature[12] = signature[13] = signature[14] = undefined;
        // The immediate vertex layout supplies two texture coordinates. Fragment shaders can sample
        // additional units using those coordinates or positions computed in the fragment itself.
        let unitLimit = this.untextured ? 0 : Math.min(2, state.unitCount);
        if (program !== null) {
            unitLimit = 0;
            this.samplerTargets.fill(0);
            for (const { unit, target } of program.samplers()) {
                const previous = this.samplerTargets[unit];
                if (unit < 0 || unit >= state.unitCount || (previous && previous !== target)) {
                    state.setError(E.GL_INVALID_OPERATION);
                    return;
                }
                this.samplerTargets[unit] = target;
                unitLimit = Math.max(unitLimit, unit + 1);
            }
        }
        for (let unit = 0; unit < unitLimit; unit++) {
            let texture: TextureObject | null;
            if (program === null) {
                texture = gl.effectiveTexture(unit);
                if (texture === null) {
                    continue;
                }
            } else {
                const target = this.samplerTargets[unit];
                if (!target) {
                    continue;
                }
                texture = gl.glslTexture(unit, target);
                if (texture === null) {
                    resources.length = 0;
                    return;
                }
            }
            if (texture.target !== E.GL_TEXTURE_2D && texture.target !== E.GL_TEXTURE_3D && texture.target !== E.GL_TEXTURE_CUBE_MAP) {
                throw new GlUnsupported('immediate texture target ' + texture.target);
            }
            const format = texture.level0Base || requireNonNull(texture.baseImage()).base;
            const dimension = texture.viewDimension() as '2d' | '3d' | 'cube';
            const stage = (this.stageSlots[unit] ??= { unit, format, env: state.units[unit].env, clampUv: false, dimension });
            stage.format = format;
            stage.clampUv = false;
            stage.dimension = dimension;
            stages[stageCount] = stage;
            // A linked fragment shader's key identifies its sampler types and units. Only the
            // fixed-function shader specializes its code for the texture format and combiner.
            if (program === null) {
                if (this.unitFormats[unit] !== format || this.unitDimensions[unit] !== dimension) {
                    this.unitFormats[unit] = format;
                    this.unitDimensions[unit] = dimension;
                    this.unitKeys[unit] = format + dimension;
                }
                signature[11 + 2 * unit] = this.unitKeys[unit];
                signature[12 + 2 * unit] = stage.env.shaderKey();
            }
            resources[stageCount * 2] = gl.realizeTexture(texture);
            resources[stageCount * 2 + 1] = texture.sampler(gpu);
            stageCount++;
        }
        // Resized only when the count changes: glyph after glyph uses the same.
        if (stages.length !== stageCount) {
            stages.length = stageCount;
        }
        if (resources.length !== stageCount * 2) {
            resources.length = stageCount * 2;
        }
        const solid = stageCount === 0 && program === null;
        const uploadStride = solid ? SOLID_STRIDE : STRIDE;
        const depthCompare = depthTest ? depthComparisons[state.depthFunc - E.GL_NEVER] : 'always';
        const depthWrite = depthTest && state.depthMask;

        const input = this.vertices;
        const lw = targets.logicalWidth;
        const lh = targets.logicalHeight;
        const translateX = (2 * vx + vw) / lw - 1;
        const translateY = (2 * vy + vh) / lh - 1;
        // A framebuffer object's texture keeps GL rows bottom-up: clip-space y flips, and so does the winding.
        const flipY = targets.bottomUp ? -1 : 1;
        for (let src = 0; src < vertices * STRIDE; src += STRIDE) {
            const w = input[src + 3];
            // GL clips against ±w in Z, WebGPU against [0,w]. Map a possibly off-surface GL viewport onto the full target.
            input[src] = (input[src] * vw) / lw + w * translateX;
            input[src + 1] = flipY * ((input[src + 1] * vh) / lh + w * translateY);
            input[src + 2] = (w + (state.depthNear > state.depthFar ? -input[src + 2] : input[src + 2])) * 0.5;
        }
        // GL_MULTISAMPLE off on a multisampled surface (GLToolkit's fillRect and drawRectangle): GL covers whole pixels
        // by their centres and writes every sample of them. WebGPU cannot turn multisampling off for a draw, so filled
        // primitives snap their vertices to the pixel edges that centre coverage implies, which is exact for the
        // axis-aligned rectangles drawn this way. Unsnapped, a rectangle from x = 0.35 covers three of the four samples
        // of column 0 and the fourth keeps the previous frame (the login screen's background after the animated one).
        if (triangles && !useUiLayer && targets.sampleCount > 1 && state.enabled.get(E.GL_MULTISAMPLE) === false) {
            const tw = targets.width,
                th = targets.height;
            for (let src = 0; src < vertices * STRIDE; src += STRIDE) {
                const w = input[src + 3];
                if (!(w > 0)) {
                    continue;
                }
                input[src] = ((2 * Math.round(((input[src] / w + 1) * tw) / 2)) / tw - 1) * w;
                input[src + 1] = (1 - (2 * Math.round(((1 - input[src + 1] / w) * th) / 2)) / th) * w;
            }
        }
        const frontFace = targets.bottomUp ? (state.frontFace === E.GL_CCW ? E.GL_CW : E.GL_CCW) : state.frontFace;

        // For non-repeating 2D textured quads (UVs strictly inside [0, 1]), clamp sampling inside
        // the sprite's UV bounds so GL_REPEAT / power-of-two padding never produces 1px edge lines.
        let clampUv = false;
        if (!triList && triangles && vertices === 4 && stageCount > 0 && stages[0].unit === 0 && stages[0].dimension === '2d') {
            let minU = input[8],
                maxU = minU,
                minV = input[9],
                maxV = minV;
            for (let i = 1; i < 4; i++) {
                const b = i * STRIDE;
                const u = input[b + 8],
                    v = input[b + 9];
                if (u < minU) {
                    minU = u;
                }
                if (u > maxU) {
                    maxU = u;
                }
                if (v < minV) {
                    minV = v;
                }
                if (v > maxV) {
                    maxV = v;
                }
            }
            if (maxU - minU > 1e-6 && maxV - minV > 1e-6 && minU >= -1e-3 && maxU <= 1.001 && minV >= -1e-3 && maxV <= 1.001) {
                clampUv = true;
                for (let i = 0; i < 4; i++) {
                    const b = i * STRIDE;
                    input[b + 12] = minU;
                    input[b + 13] = minV;
                    input[b + 14] = maxU;
                    input[b + 15] = maxV;
                }
                stages[0].clampUv = true;
            }
        }

        const sampleCount = useUiLayer ? 1 : targets.sampleCount;
        const targetFormat = useUiLayer ? COLOR_FORMAT : targets.format;
        signature[0] = triangles;
        signature[1] = cullMode;
        signature[2] = frontFace;
        signature[3] = blending && state.blendSrc;
        signature[4] = blending && state.blendDst;
        signature[17] = blending && state.blendSrcAlpha;
        signature[18] = blending && state.blendDstAlpha;
        signature[5] = useUiLayer ? 'ui' : targets.hasDepth ? depthCompare : 'color';
        signature[6] = useUiLayer ? false : depthWrite;
        signature[7] = sampleCount;
        signature[19] = targetFormat;
        signature[20] = alphaToCoverage;
        signature[21] = blending && state.blendOp;
        signature[8] = (useUiLayer ? 8 : targets.alphaBits) * 16 + state.colorMask;
        signature[9] = alpha;
        signature[10] = alpha === E.GL_NEVER || alpha === E.GL_ALWAYS ? 0 : state.alphaRef;
        signature[15] = clampUv;
        signature[16] = program === null ? undefined : program.key();
        const recentSignatures = this.recentSignatures,
            recentPipelines = this.recentPipelines;
        let cached: PipelineState | undefined;
        let hit = -1;
        for (let k = 0; k < recentPipelines.length && hit < 0; k++) {
            if (recentPipelines[k] === undefined) {
                break;
            }
            const recent = recentSignatures[k];
            let same = recent.length === signature.length;
            for (let i = 0; same && i < signature.length; i++) {
                same = signature[i] === recent[i];
            }
            if (same) {
                hit = k;
            }
        }
        if (hit >= 0) {
            cached = recentPipelines[hit];
            if (hit > 0) {
                const recent = recentSignatures[hit];
                for (let k = hit; k > 0; k--) {
                    recentSignatures[k] = recentSignatures[k - 1];
                    recentPipelines[k] = recentPipelines[k - 1];
                }
                recentSignatures[0] = recent;
                recentPipelines[0] = cached;
            }
        } else {
            // Shader keys contain only numeric fields and commas; the separator is unambiguous.
            const key = signature.join('|');
            cached = this.pipelines.get(key);
            if (!cached) {
                let layoutKey = '';
                for (let i = 0; i < stageCount; i++) {
                    layoutKey += stages[i].unit + (stages[i].dimension ?? '2d');
                }
                const opaqueUi = useUiLayer && !blending;
                const code = program !== null ? glslImmediateShader(test => program.fragmentShader(test), alpha, state.alphaRef) : immediateShader(stages, alpha, state.alphaRef, targetFormat === 'rgba16float' || targetFormat === 'rgba32float', opaqueUi);
                const module = gpu.device.createShaderModule({ label: program !== null ? 'gl-immediate-glsl' : 'gl-immediate', code });
                const colorBlend: GPUBlendComponent = { srcFactor: blendFactors[state.blendSrc], dstFactor: blendFactors[state.blendDst], operation: state.blendOp };
                const blendState: GPUBlendState | undefined = blending
                    ? useUiLayer
                        ? {
                            color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
                            alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' }
                        }
                        : { color: colorBlend, alpha: { srcFactor: blendFactors[state.blendSrcAlpha], dstFactor: blendFactors[state.blendDstAlpha], operation: state.blendOp } }
                    : undefined;
                let textureLayout: GPUBindGroupLayout | null = null;
                let uniformLayout: GPUBindGroupLayout | undefined;
                let layout: GPUPipelineLayout | 'auto' = 'auto';
                if (stageCount > 0 || uniforms) {
                    textureLayout = this.textureLayouts.get(layoutKey) ?? null;
                    if (textureLayout === null) {
                        const entries: GPUBindGroupLayoutEntry[] = [];
                        for (let i = 0; i < stageCount; i++) {
                            const u = stages[i].unit;
                            entries.push(
                                { binding: 2 * u, visibility: GPUShaderStage.FRAGMENT, texture: { viewDimension: stages[i].dimension ?? '2d' } },
                                { binding: 2 * u + 1, visibility: GPUShaderStage.FRAGMENT, sampler: {} }
                            );
                        }
                        textureLayout = gpu.device.createBindGroupLayout({ label: 'gl-immediate-tex-' + layoutKey, entries });
                        this.textureLayouts.set(layoutKey, textureLayout);
                    }
                    if (uniforms) {
                        uniformLayout = gpu.device.createBindGroupLayout({
                            entries: [{ binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { hasDynamicOffset: true, minBindingSize: uniforms.byteLength } }]
                        });
                    }
                    layout = gpu.device.createPipelineLayout({ bindGroupLayouts: uniformLayout ? [textureLayout, uniformLayout] : [textureLayout] });
                }
                const pipeline = gpu.device.createRenderPipeline({
                    label: useUiLayer ? 'gl-immediate-ui' : 'gl-immediate',
                    layout,
                    vertex: {
                        module,
                        entryPoint: solid ? 'solidVertex' : 'vertex',
                        buffers: [
                            {
                                arrayStride: uploadStride * 4,
                                attributes: solid ? SOLID_ATTRIBUTES : ATTRIBUTES
                            }
                        ]
                    },
                    fragment: {
                        module,
                        entryPoint: 'fragment',
                        targets: [
                            {
                                format: targetFormat,
                                writeMask: useUiLayer ? GPUColorWrite.ALL : state.colorMask & (targets.alphaBits ? GPUColorWrite.ALL : GPUColorWrite.RED | GPUColorWrite.GREEN | GPUColorWrite.BLUE),
                                blend: blendState
                            }
                        ]
                    },
                    primitive: { topology: triangles ? 'triangle-list' : 'line-list', frontFace: frontFace === E.GL_CCW ? 'ccw' : 'cw', cullMode },
                    depthStencil: useUiLayer || !targets.hasDepth ? undefined : { format: DEPTH_FORMAT, depthCompare, depthWriteEnabled: depthWrite },
                    multisample: { count: sampleCount, alphaToCoverageEnabled: alphaToCoverage }
                });
                cached = { pipeline, textureLayout, uniformLayout, uniformGroups: uniformLayout ? new WeakMap() : undefined };
                this.pipelines.set(key, cached);
            }
            // in front of the recent ones, in the place of the least recent
            const last = recentPipelines.length - 1;
            const recent = recentSignatures[last];
            recent.length = signature.length;
            for (let i = 0; i < signature.length; i++) {
                recent[i] = signature[i];
            }
            for (let k = last; k > 0; k--) {
                recentSignatures[k] = recentSignatures[k - 1];
                recentPipelines[k] = recentPipelines[k - 1];
            }
            recentSignatures[0] = recent;
            recentPipelines[0] = cached;
        }
        if (cached === undefined) {
            throw new Error('WebGpuGL: no immediate pipeline');
        }
        if (cached.textureLayout !== null) {
            this.bindings.syncGpu(gpu);
        }
        const group = cached.textureLayout === null ? null : this.bindings.get(gpu.device, cached.textureLayout, stages, resources as (GPUTexture | GPUSampler)[]);
        // Release the draw's GPU references while keeping the array's slots for the next glyph.
        for (let i = 0; i < resources.length; i++) {
            resources[i] = undefined;
        }
        const count = quads ? (vertices >> 2) * 6 : triList ? vertices - (vertices % 3) : triangles ? (vertices - 2) * 3 : mode === E.GL_LINE_LOOP ? vertices * 2 : vertices - (vertices % 2);
        let bytes: Uint8Array<ArrayBuffer>;
        if (!solid && !triList && triangles && vertices === 4) {
            // Sprites and glyphs arrive as 0,1,2,3. Expand to 0,1,2,0,2,3 in place (plain loops: a
            // copyWithin call costs more than these few values).
            for (let i = 0; i < 2 * STRIDE; i++) {
                input[4 * STRIDE + i] = input[2 * STRIDE + i];
            }
            for (let i = 0; i < STRIDE; i++) {
                input[3 * STRIDE + i] = input[i];
            }
            bytes = this.quadBytes;
        } else {
            const data = count <= 8 ? this.outline : new Float32Array(count * uploadStride);
            for (let i = 0; i < count; i++) {
                const v = quads ? ((i / 6) | 0) * 4 + QUAD_ORDER[i % 6] : triList ? i : triangles ? (i % 3 === 0 ? 0 : ((i / 3) | 0) + (i % 3)) : mode === E.GL_LINE_LOOP ? (((i + 1) / 2) | 0) % vertices : i;
                const src = v * STRIDE;
                const dst = i * uploadStride;
                for (let c = 0; c < uploadStride; c++) {
                    data[dst + c] = input[src + c];
                }
            }
            bytes = count <= 8 ? (solid ? this.solidBytes : this.outlineBytes)[count] : new Uint8Array(data.buffer);
        }
        const buffer = this.upload(gpu, bytes),
            offset = this.uploadOffset;
        const pass = useUiLayer ? targets.uiCurrentPass() : targets.currentPass();
        // IndexedRenderer keeps the pipeline and bindings it set on a pass, the UI layer's included: they change here.
        if (targets.passEpoch !== undefined) {
            targets.passEpoch++;
        }
        pass.setPipeline(cached.pipeline);
        if (group) {
            pass.setBindGroup(0, group);
        }
        if (uniforms && cached.uniformLayout && cached.uniformGroups) {
            // glUniform applies to subsequent draws. Snapshot the bytes before a later glUniform can change them.
            const slot = gpu.uniform(uniforms);
            let uniformGroup = cached.uniformGroups.get(slot.buffer);
            if (!uniformGroup) {
                uniformGroup = gpu.device.createBindGroup({
                    layout: cached.uniformLayout,
                    entries: [{ binding: 0, resource: { buffer: slot.buffer, size: uniforms.byteLength } }]
                });
                cached.uniformGroups.set(slot.buffer, uniformGroup);
            }
            pass.setBindGroup(1, uniformGroup, slot.offset);
        }
        if (blending) {
            pass.setBlendConstant(state);
        }
        pass.setViewport(0, 0, useUiLayer ? lw : targets.width, useUiLayer ? lh : targets.height, Math.min(state.depthNear, state.depthFar), Math.max(state.depthNear, state.depthFar));
        pass.setScissorRect(clipX, clipY, clipWidth, clipHeight);
        pass.drawImmediate(buffer, offset, bytes.byteLength, count);
    }

    private upload(gpu: GpuDevice, data: Uint8Array<ArrayBuffer>): GPUBuffer {
        if (this.epoch !== gpu.epoch) {
            this.epoch = gpu.epoch;
            this.offset = 0;
            this.chunk = 0;
        }
        if (data.byteLength > CHUNK_SIZE) {
            const buffer = gpu.device.createBuffer({ label: 'gl-immediate-large', size: data.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST });
            gpu.device.queue.writeBuffer(buffer, 0, data);
            gpu.retire(buffer);
            this.uploadOffset = 0;
            return buffer;
        }
        if (this.offset + data.byteLength > CHUNK_SIZE) {
            this.chunk++;
            this.offset = 0;
        }
        const buffer = (this.chunks[this.chunk] ??= gpu.device.createBuffer({ label: 'gl-immediate-stream', size: CHUNK_SIZE, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }));
        const offset = this.offset;
        gpu.stageDrawBytes(buffer, offset, data, true);
        this.offset += data.byteLength;
        this.uploadOffset = offset;
        return buffer;
    }

    dispose(gpu: GpuDevice | undefined): void {
        for (const buffer of this.chunks) {
            if (gpu) {
                gpu.retire(buffer);
            } else {
                buffer.destroy();
            }
        }
        this.chunks = [];
        this.bindings.dispose();
        this.epoch = -1;
        this.chunk = 0;
        this.offset = 0;
        this.pipelines.clear();
        this.textureLayouts.clear();
        this.recentPipelines.fill(undefined);
        for (const recent of this.recentSignatures) {
            recent.length = 0;
        }
        this.unitFormats.fill(undefined);
        this.unitDimensions.fill(undefined);
        this.resources.length = 0;
    }
}

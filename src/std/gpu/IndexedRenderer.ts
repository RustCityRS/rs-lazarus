// Copied by rs-lazarus from its std/src/gpu/IndexedRenderer.ts into the RuneScape 3 (rev 860)
// client (built 2015-12-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { TranslatedProgram } from './TranslatedProgram';
import type Buffer from '../java/nio/Buffer';
import { requireNonNull } from '../jvm';
import { bufferByteView, bufferElementSize } from '../java/nio/BufferBytes';
import { GLX as E, GlUnsupported } from './GlEnums';
import GlState, { ServerFlag, type ArrayPointer } from './GlState';
import GpuDevice, { COLOR_FORMAT, DEPTH_FORMAT } from './GpuDevice';
import { blendFactors, depthComparisons } from './ImmediateRenderer';
import { glBoxToRect, glLogicalBoxToRect } from './SurfaceTargets';
import type DrawPass from './DrawPass';
import type { default as WebGpuGL, WebGpuGLHost } from './WebGpuGL';
import type { BufferObject } from './BufferObject';
import { indexedShader, type IndexedStage, MODEL_TRANSFORMS_PER_PAGE } from './shaders/indexedShader';
import TextureBindingCache from './TextureBindingCache';
import { loginMaterial, loginPipelinePairs, loginVertexLayouts } from './LoginPipelines';
import { ClientVertexRanges, includeClientPointer } from './ClientVertexRange';


interface Slice {
    buffer: GPUBuffer;
    offset: number;
}
interface VertexMemory {
    buffer: GPUBuffer | null;
    offset: number;
}
interface Attribute extends VertexMemory {
    name?: number;
    baseOffset: number;
    stride: number;
    format: GPUVertexFormat;
    bytes: number;
}
// Only client arrays and unaligned VBO attributes need the highest index. Keep the
// range in the driver so ordinary indexed draws do not allocate a captured function.
class DrawIndexRange {
    data?: Uint8Array;
    firstByte = 0;
    indexBytes = 4;
    count = 0;
    element?: BufferObject;
    firstVertex?: number;
    baseVertex = 0;
    private largest = -1;

    set(data: Uint8Array | undefined, firstByte: number, count: number, element: BufferObject | undefined, indexBytes: number, firstVertex?: number, baseVertex = 0): void {
        this.data = data;
        this.firstByte = firstByte;
        this.count = count;
        this.element = element;
        this.indexBytes = indexBytes;
        this.firstVertex = firstVertex;
        this.baseVertex = baseVertex;
        this.largest = -1;
    }

    highest(): number {
        if (this.largest < 0) {
            if (this.element) {
                this.largest = this.element.highestIndex(this.firstByte, this.count, this.indexBytes);
            } else {
                const data = requireNonNull(this.data);
                const view = new DataView(data.buffer, data.byteOffset + this.firstByte, this.count * this.indexBytes);
                for (let i = 0; i < this.count; i++) {
                    this.largest = Math.max(this.largest, this.indexBytes === 2 ? view.getUint16(i * 2, true) : view.getUint32(i * 4, true));
                }
            }
        }
        return this.largest;
    }

    highestVertex(): number {
        if (this.firstVertex !== undefined) {
            return this.firstVertex + this.count - 1;
        }
        return Math.max(0, this.highest() + this.baseVertex);
    }
}

interface VertexBinding extends VertexMemory {
    name?: number;
    firstSlot: number;
    baseOffset: number;
    pointerOffset: number;
    stride: number;
    end: number;
}
interface VertexInput {
    attributes: Attribute[];
    buffers: VertexBinding[];
    bufferCount: number;
    bindingOf: number[];
    slots: number[];
    variants: PipelineVariants;
}

interface PipelineVariants {
    next?: Map<number | string, PipelineVariants>;
    lastKey?: number | string;
    lastChild?: PipelineVariants;
    pipeline?: Pipeline;
    lastTextured?: { raster: number; blend: number; alphaRef: number; combiner: number; choice: PipelineVariants };
    lastUntextured?: { raster: number; blend: number; alphaRef: number; choice: PipelineVariants };
}

function variant(node: PipelineVariants, key: number | string): PipelineVariants {
    if (node.lastKey === key && node.lastChild !== undefined) return node.lastChild;
    const next = (node.next ??= new Map());
    let child = next.get(key);
    if (child === undefined) {
        child = {};
        next.set(key, child);
    }
    node.lastKey = key;
    node.lastChild = child;
    return child;
}

// GL pointers describe each attribute independently. Attributes in the same interleaved record
// address the same GPU buffer at base + vertex * stride and can share one WebGPU binding.
function emptyVertexInput(): VertexInput {
    return { attributes: [], buffers: [], bufferCount: 0, bindingOf: [], slots: [], variants: {} };
}

// Keep the small reusable records, releasing their GPU handles when their input becomes spare.
function clearVertexHandles(input: VertexInput, firstAttribute = 0, firstBinding = 0): void {
    for (let i = firstAttribute; i < input.attributes.length; i++) input.attributes[i].buffer = null;
    for (let i = firstBinding; i < input.buffers.length; i++) input.buffers[i].buffer = null;
}

function updateVertexInput(input: VertexInput, previous: VertexInput | undefined, formats: PipelineVariants, active: number): void {
    const { slots, attributes, buffers, bindingOf } = input;
    let count = 0;
    for (let slot = 0; slot < slots.length; slot++) {
        const a = attributes[slot];
        let i = 0;
        for (; i < count; i++) {
            const b = buffers[i];
            if (b.name !== a.name || b.buffer !== a.buffer || b.baseOffset !== a.baseOffset || b.stride !== a.stride) continue;
            const start = Math.min(b.pointerOffset, a.offset),
                end = Math.max(b.end, a.offset + a.bytes);
            if (end - start > a.stride) continue;
            b.pointerOffset = start;
            b.offset = b.baseOffset + start;
            b.end = end;
            break;
        }
        if (i === count) {
            const b = buffers[count];
            if (b) {
                b.buffer = a.buffer;
                b.name = a.name;
                b.firstSlot = slots[slot];
                b.baseOffset = a.baseOffset;
                b.pointerOffset = a.offset;
                b.offset = a.baseOffset + a.offset;
                b.stride = a.stride;
                b.end = a.offset + a.bytes;
            } else {
                buffers[count] = { buffer: a.buffer, name: a.name, firstSlot: slots[slot], baseOffset: a.baseOffset, pointerOffset: a.offset, offset: a.baseOffset + a.offset, stride: a.stride, end: a.offset + a.bytes };
            }
            count++;
        }
        bindingOf[slot] = i;
    }
    input.bufferCount = count;
    clearVertexHandles(input, slots.length, count);
    if (previous && previous.slots === slots) {
        let sameLayout = true;
        for (let i = 0; i < slots.length; i++) {
            const a = attributes[i],
                old = previous.attributes[i],
                binding = bindingOf[i];
            if (binding !== previous.bindingOf[i] || a.stride !== old.stride || a.format !== old.format || a.offset - buffers[binding].pointerOffset !== old.offset - previous.buffers[binding].pointerOffset) {
                sameLayout = false;
                break;
            }
        }
        if (sameLayout) {
            input.variants = previous.variants;
            return;
        }
    }
    let layout = variant(formats, active);
    for (let i = 0; i < slots.length; i++) {
        const a = attributes[i],
            binding = bindingOf[i];
        layout = attributeLayout(layout, binding, a.stride, a.offset - buffers[binding].pointerOffset, a.format);
    }
    input.variants = layout;
}

function setAttribute(prior: Attribute | undefined, buffer: GPUBuffer, name: number | undefined, baseOffset: number, offset: number, stride: number, format: GPUVertexFormat, bytes: number): Attribute {
    if (!prior) return { buffer, name, baseOffset, offset, stride, format, bytes };
    prior.buffer = buffer;
    prior.name = name;
    prior.baseOffset = baseOffset;
    prior.offset = offset;
    prior.stride = stride;
    prior.format = format;
    prior.bytes = bytes;
    return prior;
}


const formatIds: Partial<Record<GPUVertexFormat, number>> = { float32: 0, float32x2: 1, float32x3: 2, float32x4: 3, unorm8x4: 4, 'unorm8x4-bgra': 5 };

// A layout's enabled-slot mask fixes both the number and order of its attributes.
// The driver's usual descriptors fit in 38 exact integer bits (16 + 16 + 3 + 3).
function attributeLayout(parent: PipelineVariants, binding: number, stride: number, offset: number, format: GPUVertexFormat): PipelineVariants {
    const id = formatIds[format];
    if (stride >= 0 && stride <= 65535 && offset >= 0 && offset <= 65535 && binding < 8 && id !== undefined) {
        return variant(parent, (stride * 65536 + offset) * 64 + binding * 8 + id);
    }
    return variant(parent, binding + '/' + stride + '/' + offset + '/' + format);
}

function capturedInput(layouts: GPUVertexBufferLayout[], formats: PipelineVariants): { variants: PipelineVariants; slots: number[] } {
    const attributes = layouts
        .flatMap((layout, i) =>
            Array.from(layout.attributes, a => ({
                slot: a.shaderLocation,
                binding: i,
                stride: layout.arrayStride,
                offset: a.offset,
                format: a.format
            }))
        )
        .sort((a, b) => a.slot - b.slot);
    const slots = attributes.map(a => a.slot);
    let layout = variant(
        formats,
        slots.reduce((mask, slot) => mask | (1 << slot), 0)
    );
    for (const a of attributes) layout = attributeLayout(layout, a.binding, a.stride, a.offset, a.format);
    return { variants: layout, slots };
}

function vertexLayouts(input: VertexInput): GPUVertexBufferLayout[] {
    const layouts = input.buffers.slice(0, input.bufferCount).map(b => ({ arrayStride: b.stride, attributes: [] as GPUVertexAttribute[] }));
    for (let i = 0; i < input.slots.length; i++) {
        const a = input.attributes[i],
            binding = input.bindingOf[i];
        layouts[binding].attributes.push({ shaderLocation: input.slots[i], offset: a.offset - input.buffers[binding].pointerOffset, format: a.format });
    }
    return layouts;
}
interface Pipeline {
    value: GPURenderPipeline;
    textureLayout: GPUBindGroupLayout;
    inputs: UniformInputs;
}

// Only the fixed loginPipelinePairs are shared across contexts. Textures, bindings and uniforms belong to each context.
const prewarmedPipelines = new WeakMap<GPUDevice, Map<string, Promise<Pipeline>>>();

const CHUNK_BYTES = 1024 * 1024;
/** Alpha blending into the supersampled window's UI layer, which keeps premultiplied colour (as ImmediateRenderer's). */
const UI_BLEND: GPUBlendState = {
    color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
    alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' }
};
const ENV_COLORS = 192;
const BASE_FLOATS = ENV_COLORS + 3 * 4;
const LIGHT_FLOATS = 8 * 16;

const UNIFORM_SLOTS = 4;
/** the per-model uniform: modelview and normal matrix */
const TRANSFORM_FLOATS = 32;
const TRANSFORM_BYTES = TRANSFORM_FLOATS * 4;
const TRANSFORM_PAGE_BYTES = MODEL_TRANSFORMS_PER_PAGE * TRANSFORM_BYTES;

class DrawUniforms {
    readonly values: Float32Array<ArrayBuffer>;
    readonly words: Uint32Array<ArrayBuffer>;
    readonly bytes: Uint8Array<ArrayBuffer>;
    readonly slotWords: Uint32Array<ArrayBuffer>[];
    readonly slotSlices: (Slice | undefined)[] = [undefined, undefined, undefined, undefined];
    readonly slotHash = new Int32Array(UNIFORM_SLOTS);
    slotEpoch = -1;
    slotCount = 0;
    slotCursor = 0;
    activeSlot = -1;
    fullInitialized = false;
    revision = -1;
    transformRevision = -1;
    modelviewVersion = -1;
    normalModelviewVersion = -1;
    projectionVersion = -1;
    lightMask = 0;
    inputs?: UniformInputs;
    registers?: Float32Array;
    width = -1;
    height = -1;
    bottomUp = false;
    /** Bind groups by material and transform buffers. Register-only shaders use the material buffer as both keys. */
    readonly groups = new WeakMap<GPUBuffer, WeakMap<GPUBuffer, GPUBindGroup>>();
    lastGroupBuffer?: GPUBuffer;
    lastTransformBuffer?: GPUBuffer;
    lastGroup?: GPUBindGroup;
    readonly pipelineLayouts = new WeakMap<GPUBindGroupLayout, GPUPipelineLayout>();
    layout?: GPUBindGroupLayout;

    constructor(extra: number, readonly transformBindingBytes: number) {
        this.values = new Float32Array(BASE_FLOATS + extra);
        this.words = new Uint32Array(this.values.buffer);
        this.bytes = new Uint8Array(this.values.buffer);
        this.slotWords = [new Uint32Array(this.words.length), new Uint32Array(this.words.length), new Uint32Array(this.words.length), new Uint32Array(this.words.length)];
    }

    computeHash(): number {
        const w = this.words;
        let h = (w[0] ^ w[5] ^ w[10] ^ w[12] ^ w[13] ^ w[14] ^ w[100] ^ w[101] ^ w[102] ^ w[103]) | 0;
        if (w.length > BASE_FLOATS) {
            h = (h ^ w[BASE_FLOATS] ^ w[BASE_FLOATS + 4]) | 0;
        }
        return h;
    }

    matchesSlot(slot: number, length: number): boolean {
        // Every layout consists of complete vec4s. Compare their raw words so signed zero
        // and distinct NaN payloads keep their shader-visible bit patterns.
        const words = this.words,
            uploaded = this.slotWords[slot];
        for (let i = 0; i < length; i += 4) {
            if (words[i] !== uploaded[i] || words[i + 1] !== uploaded[i + 1] || words[i + 2] !== uploaded[i + 2] || words[i + 3] !== uploaded[i + 3]) {
                return false;
            }
        }
        return true;
    }

    reset(): void {
        this.slotEpoch = -1;
        this.slotCount = 0;
        this.slotCursor = 0;
        this.activeSlot = -1;
        this.fullInitialized = false;
        for (let i = 0; i < UNIFORM_SLOTS; i++) {
            this.slotSlices[i] = undefined;
        }
        this.inputs = undefined;
        this.registers = undefined;
        this.layout = undefined;
        this.lastGroupBuffer = undefined;
        this.lastTransformBuffer = undefined;
        this.lastGroup = undefined;
        this.revision = -1;
        this.transformRevision = -1;
        this.modelviewVersion = -1;
        this.normalModelviewVersion = -1;
        this.projectionVersion = -1;
    }
}

interface UniformInputs {
    normal: boolean;
    currentNormal: boolean;
    lit: boolean;
    fog: boolean;
    textureMatrices: number[];
    texCoords: number[];
    envColors: number[];
    planes: { unit: number; coord: number }[];
    /** A translated program: its registers follow the block. */
    translated?: boolean;
}

function uniformInputs(s: GlState, slots: number[], stages: IndexedStage[], program: TranslatedProgram | null): UniformInputs {
    const envColors = stages.filter(stage => stage.env.usesConstantColor()).map(stage => stage.unit);
    if (program !== null) {
        return { normal: program.normalMatrix, currentNormal: true, lit: false, fog: true, textureMatrices: [], texCoords: [0, 1, 2].filter(t => !slots.includes(3 + t)), envColors, planes: [], translated: true };
    }
    const lit = s.isEnabled(E.GL_LIGHTING);
    const inputs: UniformInputs = { normal: lit, currentNormal: lit, lit, fog: s.isEnabled(E.GL_FOG), textureMatrices: [], texCoords: [], envColors, planes: [] };
    for (const { unit } of stages) {
        inputs.textureMatrices.push(unit);
        const index = s.units[unit].coordinateIndex;
        if (!slots.includes(3 + index)) inputs.texCoords.push(index);
        for (let c = 0; c < 4; c++) {
            if (!s.units[unit].genEnabled[c]) continue;
            const mode = s.units[unit].gen[c].mode;
            if (mode === E.GL_NORMAL_MAP || mode === E.GL_REFLECTION_MAP) inputs.normal = true;
            else inputs.planes.push({ unit, coord: c });
        }
    }
    return inputs;
}

function pipelineChoice(root: PipelineVariants, s: GlState, stages: IndexedStage[], combinerIds: Map<string, number>, program: TranslatedProgram | null, sampleCount: number, alphaBits: number): PipelineVariants {
    // Scenery models alternate vertex buffers and textures thousands of times per draw.
    // For a single ordinary RGBA stage its shader depends only on the combiner and raster state.
    if (s.depthNear > s.depthFar) root = variant(root, 'reversed-depth');
    if (s.alphaToCoverageEnabled(sampleCount)) root = variant(root, 'alpha-to-coverage');
    if (s.separateAlpha && s.isEnabled(E.GL_BLEND)) root = variant(root, -0x100000 - s.blendSrcAlpha * 65536 - s.blendDstAlpha);
    if (s.colorMask !== 15) root = variant(root, -1 - s.colorMask);
    if (program === null && stages.length === 1) {
        const stage = stages[0];
        const gen = s.units[0].genEnabled;
        if (stage.unit === 0 && s.units[0].coordinateIndex === 0 && stage.target === E.GL_TEXTURE_2D && stage.format === E.GL_RGBA && !(gen[0] || gen[1] || gen[2] || gen[3])) {
            // The seven fixed-function enables occupy bits 0–6. Both compare functions
            // run from GL_NEVER to GL_ALWAYS (three bits each). Preserve the float
            // cutoff separately. Each draw still binds its own texture and light uniforms.
            const raster =
                sampleCount * 0x200000 +
                ((s.enabled.mask & 127) |
                    (+s.depthMask << 7) |
                    ((s.depthFunc - E.GL_NEVER) << 8) |
                    ((s.alphaFunc - E.GL_NEVER) << 11) |
                    (+(s.cullFaceMode === E.GL_FRONT) << 14) |
                    (+(s.frontFace === E.GL_CCW) << 15) |
                    (+(s.colorMaterialFace !== E.GL_BACK) << 16) |
                    ((s.fog.mode === E.GL_LINEAR ? 0 : s.fog.mode === E.GL_EXP ? 1 : 2) << 17) |
                    (+(alphaBits !== 0) << 19));
            const blend = s.blendSrc * 65536 + s.blendDst;
            const combiner = stage.env.indexedCombinerId(combinerIds);
            const hit = root.lastTextured;
            if (hit && hit.raster === raster && hit.blend === blend && hit.alphaRef === s.alphaRef && hit.combiner === combiner) return hit.choice;
            const choice = resolvePipelineChoice(root, s, stages, combinerIds, program, sampleCount, alphaBits);
            if (hit) {
                hit.raster = raster;
                hit.blend = blend;
                hit.alphaRef = s.alphaRef;
                hit.combiner = combiner;
                hit.choice = choice;
            } else root.lastTextured = { raster, blend, alphaRef: s.alphaRef, combiner, choice };
            return choice;
        }
    }
    if (program === null && stages.length === 0) {
        const raster =
            sampleCount * 0x200000 +
            ((s.enabled.mask & 127) |
                (+s.depthMask << 7) |
                ((s.depthFunc - E.GL_NEVER) << 8) |
                ((s.alphaFunc - E.GL_NEVER) << 11) |
                (+(s.cullFaceMode === E.GL_FRONT) << 14) |
                (+(s.frontFace === E.GL_CCW) << 15) |
                (+(s.colorMaterialFace !== E.GL_BACK) << 16) |
                ((s.fog.mode === E.GL_LINEAR ? 0 : s.fog.mode === E.GL_EXP ? 1 : 2) << 17) |
                (+(alphaBits !== 0) << 19));
        const blend = s.blendSrc * 65536 + s.blendDst;
        const hit = root.lastUntextured;
        if (hit && hit.raster === raster && hit.blend === blend && hit.alphaRef === s.alphaRef) return hit.choice;
        const choice = resolvePipelineChoice(root, s, stages, combinerIds, program, sampleCount, alphaBits);
        if (hit) {
            hit.raster = raster;
            hit.blend = blend;
            hit.alphaRef = s.alphaRef;
            hit.choice = choice;
        } else root.lastUntextured = { raster, blend, alphaRef: s.alphaRef, choice };
        return choice;
    }
    return resolvePipelineChoice(root, s, stages, combinerIds, program, sampleCount, alphaBits);
}

function resolvePipelineChoice(root: PipelineVariants, s: GlState, stages: IndexedStage[], combinerIds: Map<string, number>, program: TranslatedProgram | null, sampleCount: number, alphaBits: number): PipelineVariants {
    const flags = s.enabled.mask;
    const cull = flags & ServerFlag.Cull ? (s.cullFaceMode === E.GL_FRONT ? 1 : 2) : 0;
    const depth = (flags & ServerFlag.Depth) !== 0;
    const blend = (flags & ServerFlag.Blend) !== 0;
    const alpha = flags & ServerFlag.Alpha ? s.alphaFunc : E.GL_ALWAYS;
    const lighting = (flags & ServerFlag.Lighting) !== 0;
    const tracked = (flags & ServerFlag.ColorMaterial) !== 0 && s.colorMaterialFace !== E.GL_BACK;
    const fog = !(flags & ServerFlag.Fog) ? 0 : s.fog.mode === E.GL_LINEAR ? 1 : s.fog.mode === E.GL_EXP ? 2 : 3;
    const otherBlend = blend && (s.blendSrc !== E.GL_SRC_ALPHA || s.blendDst !== E.GL_ONE_MINUS_SRC_ALPHA || s.blendOp !== 'add');
    const otherRef = alpha !== E.GL_ALWAYS && alpha !== E.GL_NEVER && s.alphaRef !== 0;
    // Common alpha blending and a zero cutoff need only the raster key. Other
    // factors and cutoffs get their own branches with their exact GL values.
    const raster =
        cull |
        (+(s.frontFace === E.GL_CCW) << 2) |
        (+depth << 3) |
        (+(depth && s.depthMask) << 4) |
        ((depth ? s.depthFunc - E.GL_NEVER : 0) << 5) |
        ((alpha - E.GL_NEVER) << 8) |
        (+(program !== null) << 11) |
        (+lighting << 12) |
        (+tracked << 13) |
        (+(alphaBits !== 0) << 14) |
        (+blend << 15) |
        (fog << 16) |
        (+otherBlend << 18) |
        (+otherRef << 19);
    let choice = variant(root, raster + sampleCount * 0x200000);
    if (otherBlend) {
        const opCode = s.blendOp === 'add' ? 0 : s.blendOp === 'subtract' ? 1 : s.blendOp === 'reverse-subtract' ? 2 : s.blendOp === 'min' ? 3 : 4;
        choice = variant(choice, s.blendSrc * 65536 + s.blendDst + opCode * 0x100000000);
    }
    if (otherRef) choice = variant(choice, s.alphaRef);
    for (const stage of stages) {
        const unit = s.units[stage.unit];
        if (program === null && unit.coordinateIndex !== stage.unit) choice = variant(choice, -16 - unit.coordinateIndex);
        let texgen = 0;
        if (program === null && (unit.genEnabled[0] || unit.genEnabled[1] || unit.genEnabled[2] || unit.genEnabled[3]))
            for (let c = 0; c < 4; c++) {
                if (!unit.genEnabled[c]) continue;
                const mode = unit.gen[c].mode;
                if (mode === E.GL_REFLECTION_MAP) choice = variant(choice, -8 - c);
                const code = mode === E.GL_OBJECT_LINEAR ? 1 : mode === E.GL_EYE_LINEAR ? 2 : 3;
                texgen |= code << (2 * c);
            }
        // The four supported GL texture targets fit in two bits, including 1D
        // textures, which use a 2D WebGPU view and different shader coordinates.
        const target = stage.target === E.GL_TEXTURE_2D ? 0 : stage.target === E.GL_TEXTURE_1D ? 1 : stage.target === E.GL_TEXTURE_3D ? 2 : 3;
        // Base formats run from GL_ALPHA through GL_LUMINANCE_ALPHA. Their three bits,
        // the eight texgen bits, two unit bits and two target bits leave one exact key per stage.
        const shape = (stage.format - E.GL_ALPHA) * 4096 + texgen * 16 + stage.unit * 4 + target;
        choice = variant(choice, stage.env.indexedCombinerId(combinerIds) * 32768 + shape);
    }
    return choice;
}

// The modelview and normal matrix are not in the block: see `IndexedRenderer.transformFor`.
function projectionUniform(block: DrawUniforms, s: GlState): void {
    const projVer = s.projectionVersion;
    if (block.projectionVersion !== projVer) {
        block.values.set(s.projection, 16);
        block.projectionVersion = projVer;
    }
}

/** The transposed inverse modelview (the normal matrix), at `at` in `out`; zeros for a singular one. */
function normalMatrix(s: GlState, out: Float32Array, at: number): void {
    const inverse = s.modelviewInverse();
    if (!inverse) {
        out.fill(0, at, at + 16);
        return;
    }
    out[at] = inverse[0];
    out[at + 1] = inverse[4];
    out[at + 2] = inverse[8];
    out[at + 3] = inverse[12];
    out[at + 4] = inverse[1];
    out[at + 5] = inverse[5];
    out[at + 6] = inverse[9];
    out[at + 7] = inverse[13];
    out[at + 8] = inverse[2];
    out[at + 9] = inverse[6];
    out[at + 10] = inverse[10];
    out[at + 11] = inverse[14];
    out[at + 12] = inverse[3];
    out[at + 13] = inverse[7];
    out[at + 14] = inverse[11];
    out[at + 15] = inverse[15];
}

// `bottomUp`: the target keeps GL rows bottom-up (a framebuffer object), so clip-space y flips.
function uniforms(u: Float32Array<ArrayBuffer>, s: GlState, inputs: UniformInputs, width: number, height: number, registers?: Float32Array, bottomUp = false): void {
    if (inputs.normal || inputs.currentNormal) u.set(s.currentNormal, 104);
    for (const t of inputs.textureMatrices) u.set(s.fixedTextureMatrix(t), 48 + 16 * t);
    for (const t of inputs.texCoords) u.set(s.units[t].texCoord, 132 + 4 * t);
    for (const t of inputs.envColors) u.set(s.units[t].env.color, ENV_COLORS + 4 * t);
    for (const { unit, coord } of inputs.planes) {
        const g = s.units[unit].gen[coord];
        u.set(g.mode === E.GL_OBJECT_LINEAR ? g.objectPlane : g.eyePlane, 144 + 16 * unit + 4 * coord);
    }
    const v = s.viewport,
        x = v[0],
        y = v[1],
        w = v[2],
        h = v[3];
    const flip = bottomUp ? -1 : 1;
    u[96] = w / width;
    u[97] = (flip * h) / height;
    u[98] = (2 * x + w) / width - 1;
    u[99] = flip * ((2 * y + h) / height - 1);
    u.set(s.currentColor, 100);
    if (inputs.fog) {
        u.set(s.fog.color, 124);
        u[128] = s.fog.start;
        u[129] = s.fog.end;
        u[130] = s.fog.density;
    }
    if (inputs.lit) {
        u.set(s.materialFront.ambient, 108);
        u.set(s.materialFront.diffuse, 112);
        u.set(s.materialFront.emission, 116);
        u.set(s.lightModelAmbient, 120);
        for (let i = 0; i < s.lights.length; i++) {
            const l = s.lights[i],
                p = BASE_FLOATS + i * 16;
            u[p + 15] = +((s.enabled.mask & (ServerFlag.Light0 << i)) !== 0);
            if (u[p + 15] === 0) continue;
            if (l.range >= 0) u[p + 15] = -(l.range + 1);
            u.set(l.ambient, p);
            u.set(l.diffuse, p + 4);
            u.set(l.position, p + 8);
            u[p + 12] = l.constantAttenuation;
            u[p + 13] = l.linearAttenuation;
            u[p + 14] = l.quadraticAttenuation;
        }
    }
    if (inputs.translated && registers) u.set(registers, BASE_FLOATS);
}

/** Native indexed triangle submission. VBOs preserve their GL stores across draws. Client arrays and uniform
 * values enter a submission-local upload stream so later writes cannot alter vertices of an earlier draw. */
export default class IndexedRenderer {
    private readonly clipRect = { x: 0, y: 0, width: 0, height: 0 };
    private generation = 0;
    private warming?: Promise<void>;
    private readonly formats: PipelineVariants = {};
    private combinerIds = new Map<string, number>();
    private readonly modules = new Map<string, GPUShaderModule>();
    private readonly textureLayouts = new Map<string, GPUBindGroupLayout>();
    private readonly uniformInputs = new Map<string, UniformInputs>();
    private readonly textureGroups = new TextureBindingCache();
    private readonly stageByUnit: IndexedStage[] = [];
    private readonly stagesByMask: IndexedStage[][] = [];
    private readonly drawTextures: (GPUTexture | GPUSampler | undefined)[] = [];
    private workInput = emptyVertexInput();
    private clientInput = emptyVertexInput();
    private readonly vertexInputs: (VertexInput | undefined)[] = [];
    private readonly indexRange = new DrawIndexRange();
    private readonly clientBuffers = new ClientVertexRanges();
    private clientUploads = new WeakMap<ArrayBufferLike, { slice: Slice; start: number; end: number; epoch: number }>();
    private readonly slotLists: number[][] = [];
    private pointers?: ArrayPointer[];
    private readonly programPointers = new WeakMap<ReadonlyMap<number, number>, ArrayPointer[]>();
    private activePointers?: ArrayPointer[];
    private lastInput?: VertexInput;
    private vertexEpoch = -1;
    private readonly unlit = new DrawUniforms(0, TRANSFORM_PAGE_BYTES);
    private readonly lit = new DrawUniforms(LIGHT_FLOATS, TRANSFORM_PAGE_BYTES);
    private readonly translated = new Map<number, DrawUniforms>();
    private readonly direct3DUniforms = new Map<number, DrawUniforms>();
    /**
     * The per-model matrices (modelview, then normal matrix), uploaded apart from the block: a new model
     * needs only these 128 bytes, and the block (lights, fog, projection, ...) stays where it is.
     */
    private readonly transform = new Float32Array(TRANSFORM_FLOATS);
    private readonly transformBytes = new Uint8Array(this.transform.buffer);
    private transformSlice?: Slice;
    private transformVersion = -1;
    private transformEpoch = -1;
    private transformHasNormal = false;
    private readonly chunks: GPUBuffer[] = [];
    private bufferSlice?: Slice;
    private repackSlice?: Slice;
    private indexSlice?: Slice;
    private epoch = -1;
    private chunk = 0;
    private offset = 0;
    private lastPass?: DrawPass;
    private lastPassEpoch = -1;
    private lastPipeline?: GPURenderPipeline;
    private lastGroup0?: GPUBindGroup;
    private lastGroup1?: GPUBindGroup;
    private lastUniformOffset = -1;
    private lastTransformOffset = -1;
    private lastVb0?: GPUBuffer;
    private lastVb0Offset = -1;
    private lastVb1?: GPUBuffer;
    private lastVb1Offset = -1;
    private lastIb?: GPUBuffer;
    private lastIbFormat?: GPUIndexFormat;
    private lastScX = -1;
    private lastScY = -1;
    private lastScW = -1;
    private lastScH = -1;

    private uniformLayout(device: GPUDevice, block: DrawUniforms): GPUBindGroupLayout {
        if (block.layout) {
            return block.layout;
        }
        const visibility = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT;
        const entries: GPUBindGroupLayoutEntry[] = [
            { binding: 0, visibility, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: block.values.byteLength } }
        ];
        if (block.transformBindingBytes) {
            const stages = block.transformBindingBytes === TRANSFORM_PAGE_BYTES ? GPUShaderStage.VERTEX : visibility;
            entries.push({ binding: 1, visibility: stages, buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: block.transformBindingBytes } });
        }
        return block.layout = device.createBindGroupLayout({ entries });
    }

    /** The current modelview (and normal matrix, when `normal`) in the upload stream; reused while unchanged. */
    private transformFor(gpu: GpuDevice, s: GlState, normal: boolean): Slice {
        const version = s.modelviewVersion;
        const slice = this.transformSlice;
        if (slice !== undefined && this.transformEpoch === gpu.epoch && this.transformVersion === version && (this.transformHasNormal || !normal)) {
            return slice;
        }
        const t = this.transform;
        t.set(s.modelview, 0);
        // without normals the shader does not use the second matrix
        if (normal) {
            normalMatrix(s, t, 16);
        }
        this.transformSlice = this.upload(gpu, this.transformBytes, Math.max(TRANSFORM_BYTES, gpu.uniformOffsetAlignment), slice);
        this.transformVersion = version;
        this.transformEpoch = gpu.epoch;
        this.transformHasNormal = normal;
        return this.transformSlice;
    }

    private prepare(
        device: GPUDevice,
        s: GlState,
        slots: number[],
        stages: IndexedStage[],
        block: DrawUniforms,
        buffers: GPUVertexBufferLayout[],
        sampleCount: number,
        alphaBits: number,
        program: TranslatedProgram | null,
        format: GPUTextureFormat = COLOR_FORMAT,
        topology: GPUPrimitiveTopology = 'triangle-list',
        stripFormat?: GPUIndexFormat,
        ui = false,
        hasDepth = true
    ) {
        const blend = s.isEnabled(E.GL_BLEND),
            depth = s.isEnabled(E.GL_DEPTH_TEST);
        // Meshes first seen as the camera turns often differ only in vertex stride and offsets.
        // Those require distinct pipelines but can share shader code, layouts and texture bindings.
        const code = indexedShader(s, slots, stages, program, format === 'rgba16float' || format === 'rgba32float', ui && !blend);
        let module = this.modules.get(code);
        if (!module) {
            module = device.createShaderModule({ label: 'gl-indexed', code });
            this.modules.set(code, module);
        }
        const layoutKey = stages.map(t => t.unit + ':' + t.dimension).join(',');
        let textureLayout = this.textureLayouts.get(layoutKey);
        if (!textureLayout) {
            const entries: GPUBindGroupLayoutEntry[] = [];
            for (const t of stages) {
                entries.push(
                    { binding: t.unit * 2, visibility: GPUShaderStage.FRAGMENT, texture: { viewDimension: t.dimension } },
                    { binding: t.unit * 2 + 1, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } }
                );
            }
            textureLayout = device.createBindGroupLayout({ entries });
            this.textureLayouts.set(layoutKey, textureLayout);
        }
        let layout = block.pipelineLayouts.get(textureLayout);
        if (!layout) {
            layout = device.createPipelineLayout({ bindGroupLayouts: [textureLayout, this.uniformLayout(device, block)] });
            block.pipelineLayouts.set(textureLayout, layout);
        }
        const cull = s.isEnabled(E.GL_CULL_FACE) ? (s.cullFaceMode === E.GL_FRONT ? 'front' : 'back') : 'none';
        const blendState: GPUBlendComponent = { srcFactor: blendFactors[s.blendSrc], dstFactor: blendFactors[s.blendDst], operation: s.blendOp };
        const descriptor: GPURenderPipelineDescriptor = {
            label: 'gl-indexed',
            layout,
            vertex: { module, entryPoint: 'vertex', buffers },
            fragment: {
                module,
                entryPoint: 'fragment',
                targets: [
                    {
                        format,
                        writeMask: ui ? GPUColorWrite.ALL : s.colorMask & (alphaBits ? GPUColorWrite.ALL : GPUColorWrite.RED | GPUColorWrite.GREEN | GPUColorWrite.BLUE),
                        // The UI layer keeps premultiplied colour for its composite (ImmediateRenderer's UI blend).
                        blend: !blend ? undefined : ui ? UI_BLEND : { color: blendState, alpha: { srcFactor: blendFactors[s.blendSrcAlpha], dstFactor: blendFactors[s.blendDstAlpha], operation: s.blendOp } }
                    }
                ]
            },
            primitive: { topology, stripIndexFormat: stripFormat, frontFace: s.frontFace === E.GL_CCW ? 'ccw' : 'cw', cullMode: cull },
            depthStencil: ui || !hasDepth ? undefined : { format: DEPTH_FORMAT, depthWriteEnabled: depth && s.depthMask, depthCompare: depth ? depthComparisons[s.depthFunc - E.GL_NEVER] : 'always' },
            multisample: { count: sampleCount, alphaToCoverageEnabled: s.alphaToCoverageEnabled(sampleCount) }
        };
        // Geometry layouts and texture formats can use the same subset of GL uniform state.
        // Intern that subset once at pipeline creation so a draw can compare its identity.
        const fields = uniformInputs(s, slots, stages, program);
        const key = JSON.stringify(fields);
        const inputs = this.uniformInputs.get(key) ?? fields;
        if (inputs === fields) {
            this.uniformInputs.set(key, fields);
        }
        return { descriptor, textureLayout, inputs };
    }

    // Run after makeCurrent returns. A single asynchronous compilation is in flight at a time. Every
    // actual draw can still compile synchronously if it arrives before its captured variant is ready.
    prewarm(gpu: GpuDevice, sampleCount: number, alphaBits: number): Promise<void> {
        if (this.warming) {
            return this.warming;
        }
        const generation = this.generation;
        const active = () => generation === this.generation && !gpu.lost;
        this.warming = new Promise<void>(resolve => setTimeout(resolve, 0)).then(async () => {
            if (!active() || typeof gpu.device.createRenderPipelineAsync !== 'function') {
                return;
            }
            let shared = prewarmedPipelines.get(gpu.device);
            if (!shared) {
                prewarmedPipelines.set(gpu.device, shared = new Map());
            }
            const materials = new Map<number, ReturnType<typeof loginMaterial>>();
            for (const [geometry, material] of loginPipelinePairs) {
                if (!active()) {
                    return;
                }
                let spec = materials.get(material);
                if (!spec) {
                    spec = loginMaterial(material);
                    materials.set(material, spec);
                }
                const { state, stages } = spec,
                    layouts = loginVertexLayouts[geometry];
                const { variants, slots } = capturedInput(layouts, this.formats);
                if (state.isEnabled(E.GL_VERTEX_PROGRAM_ARB)) {
                    continue;
                }
                const choice = pipelineChoice(variants, state, stages, this.combinerIds, null, sampleCount, alphaBits);
                const key = [geometry, material, sampleCount, Number(alphaBits !== 0)].join('/');
                if (choice.pipeline) {
                    if (!shared.has(key)) {
                        shared.set(key, Promise.resolve(choice.pipeline));
                    }
                    continue;
                }
                let pending = shared.get(key);
                try {
                    if (!pending) {
                        const block = state.isEnabled(E.GL_LIGHTING) ? this.lit : this.unlit;
                        const { descriptor, textureLayout, inputs } = this.prepare(gpu.device, state, slots, stages, block, layouts, sampleCount, alphaBits, null);
                        pending = gpu.device.createRenderPipelineAsync(descriptor).then(value => ({ value, textureLayout, inputs }));
                        shared.set(key, pending);
                    }
                    const pipeline = await pending;
                    if (!active()) {
                        return;
                    }
                    choice.pipeline ??= pipeline;
                } catch {
                    // Leave a rejected variant to the normal draw-time creation path.
                    if (shared.get(key) === pending) {
                        shared.delete(key);
                    }
                }
            }
        });
        return this.warming;
    }

    private upload(gpu: GpuDevice, bytes: Uint8Array, align = 4, reuse?: Slice): Slice {
        if (this.epoch !== gpu.epoch) {
            this.epoch = gpu.epoch;
            this.chunk = this.offset = 0;
        }
        const size = (bytes.length + 3) & ~3;
        const usage = GPUBufferUsage.VERTEX | GPUBufferUsage.INDEX | GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST;
        let buffer: GPUBuffer, at: number;
        if (size > CHUNK_BYTES) {
            buffer = gpu.device.createBuffer({ label: 'gl-indexed-large', size, usage });
            gpu.retire(buffer);
            at = 0;
        } else {
            at = (this.offset + align - 1) & ~(align - 1);
            if (at + size > CHUNK_BYTES) {
                this.chunk++;
                at = 0;
            }
            buffer = this.chunks[this.chunk] ??= gpu.device.createBuffer({ label: 'gl-indexed-stream', size: CHUNK_BYTES, usage });
            this.offset = at + size;
        }
        gpu.stageDrawBytes(buffer, at, bytes, size <= CHUNK_BYTES, size);
        if (reuse) {
            reuse.buffer = buffer;
            reuse.offset = at;
            return reuse;
        }
        return { buffer, offset: at };
    }

    private attribute(gl: WebGpuGL, gpu: GpuDevice, p: ArrayPointer, loc: number, prior: Attribute | undefined): Attribute {
        const stored = gl.getBuffer(p.buffer),
            nio = p.client;
        const bytesPerValue = p.componentBytes;
        const stride = p.stride || p.size * bytesPerValue;
        const offset = p.offset + (nio ? p.clientPosition * bufferElementSize(nio) : 0);
        if (!stored && !nio) {
            throw new GlUnsupported('indexed vertex attribute ' + loc + ' has no backing store');
        }
        const format = p.directFormat;
        if (offset & 3 || stride & 3 || format === undefined) {
            const data = stored?.data ?? bufferByteView(requireNonNull(nio), 0, requireNonNull(nio).capacity());
            const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
            const values = new Float32Array((this.indexRange.highestVertex() + 1) * 4);
            for (let i = 0; i < values.length / 4; i++) {
                values[i * 4 + 3] = 1;
                for (let j = 0; j < p.size; j++) {
                    const at = offset + stride * i + bytesPerValue * j;
                    values[4 * i + (p.bgra && j < 3 ? 2 - j : j)] = p.component(view, at);
                }
            }
            const upload = (this.repackSlice = this.upload(gpu, new Uint8Array(values.buffer), 4, this.repackSlice));
            return setAttribute(prior, upload.buffer, undefined, 0, upload.offset, 16, 'float32x4', 16);
        }
        if (stored) {
            const align = stride > 4 && stride <= 64 ? stride : 4;
            const slice = (this.bufferSlice = gl.realizeBufferSlice(stored, this.bufferSlice, align));
            return setAttribute(prior, slice.buffer, p.buffer, slice.offset, offset, stride, format, p.size * bytesPerValue);
        } else {
            const buffer = requireNonNull(nio);
            const range = requireNonNull(this.clientBuffers.get(buffer));
            if (range.gpu === undefined) {
                const bytes = bufferByteView(buffer, 0, buffer.capacity());
                const start = bytes.byteOffset + range.start,
                    end = bytes.byteOffset + range.end;
                const priorUpload = this.clientUploads.get(bytes.buffer);
                if (
                    priorUpload &&
                    priorUpload.epoch === gpu.epoch &&
                    start >= priorUpload.start &&
                    end <= priorUpload.end &&
                    ((start - priorUpload.start) & 3) === 0 &&
                    gpu.matchesDrawBytes(priorUpload.slice.buffer, priorUpload.slice.offset + start - priorUpload.start, bytes, range.start, range.end)
                ) {
                    range.gpu = priorUpload.slice.buffer;
                    range.offset = priorUpload.slice.offset + start - priorUpload.start;
                } else {
                    // Each draw range holds its own buffer/offset pair. Reusing the backing's
                    // cached slice cannot change an earlier range from another view of the same bytes.
                    const slice = this.upload(gpu, bytes.subarray(range.start, range.end), 4, priorUpload?.slice);
                    range.gpu = slice.buffer;
                    range.offset = slice.offset;
                    if (priorUpload) {
                        priorUpload.start = start;
                        priorUpload.end = end;
                        priorUpload.epoch = gpu.epoch;
                    } else {
                        this.clientUploads.set(bytes.buffer, { slice, start, end, epoch: gpu.epoch });
                    }
                }
            }
            return setAttribute(prior, range.gpu, undefined, 0, range.offset + offset - range.start, stride, format, p.size * bytesPerValue);
        }
    }

    draw(gl: WebGpuGL, host: WebGpuGLHost, count: number, indices: Buffer | null | bigint | number, indexBytes = 4, topology: GPUPrimitiveTopology = 'triangle-list', baseVertex = 0, overrideElement?: BufferObject): void {
        if (typeof indices === 'bigint') {
            this.drawOffset(gl, host, count, Number(indices), indexBytes, topology, baseVertex, overrideElement);
            return;
        }
        if (typeof indices === 'number') {
            this.runDraw(gl, host, count, indices, -1, undefined, indexBytes, topology, baseVertex, overrideElement);
            return;
        }
        this.runDraw(gl, host, count, -1, -1, indices, indexBytes, topology, baseVertex, overrideElement);
    }

    drawOffset(gl: WebGpuGL, host: WebGpuGLHost, count: number, byteOffset: number, indexBytes = 4, topology: GPUPrimitiveTopology = 'triangle-list', baseVertex = 0, overrideElement?: BufferObject): void {
        this.runDraw(gl, host, count, -1, byteOffset, undefined, indexBytes, topology, baseVertex, overrideElement);
    }

    drawClientIndexBytes(gl: WebGpuGL, host: WebGpuGLHost, count: number, bytes: Uint8Array, indexBytes = 2, topology: GPUPrimitiveTopology = 'triangle-list', baseVertex = 0): void {
        this.runDraw(gl, host, count, -1, -1, bytes, indexBytes, topology, baseVertex, undefined);
    }

    private runDraw(
        gl: WebGpuGL,
        host: WebGpuGLHost,
        count: number,
        firstVertex: number,
        elemByteOffset: number,
        clientIndices: Buffer | Uint8Array | null | undefined,
        indexBytes: number,
        topology: GPUPrimitiveTopology,
        baseVertex: number,
        overrideElement?: BufferObject
    ): void {
        // A framebuffer object's texture keeps GL rows bottom-up, which flips the winding of what is drawn into it.
        const s = gl.state;
        if (!host.targets().bottomUp) {
            this.runDrawInto(gl, host, count, firstVertex, elemByteOffset, clientIndices, indexBytes, topology, baseVertex, overrideElement);
            return;
        }
        const frontFace = s.frontFace;
        s.frontFace = frontFace === E.GL_CCW ? E.GL_CW : E.GL_CCW;
        try {
            this.runDrawInto(gl, host, count, firstVertex, elemByteOffset, clientIndices, indexBytes, topology, baseVertex, overrideElement);
        } finally {
            s.frontFace = frontFace;
        }
    }

    private runDrawInto(
        gl: WebGpuGL,
        host: WebGpuGLHost,
        count: number,
        firstVertex: number,
        elemByteOffset: number,
        clientIndices: Buffer | Uint8Array | null | undefined,
        indexBytes: number,
        topology: GPUPrimitiveTopology,
        baseVertex: number,
        overrideElement?: BufferObject
    ): void {
        try {
            this.drawElements(gl, host, count, firstVertex, elemByteOffset, clientIndices, indexBytes, topology, baseVertex, overrideElement);
        } catch (error) {
            clearVertexHandles(this.workInput);
            if (this.lastInput) {
                clearVertexHandles(this.lastInput);
            }
            this.lastInput = undefined;
            throw error;
        } finally {
            if (this.clientBuffers.size !== 0) {
                this.clientBuffers.clear();
            }
            this.indexRange.data = undefined;
            this.indexRange.element = undefined;
            // Keep the backing array's capacity between draws. A cached group holds weak keys;
            // no strong reference to a deleted texture should survive a successful or failed draw.
            const resources = this.drawTextures;
            for (let i = 0; i < resources.length; i++) {
                resources[i] = undefined;
            }
        }
    }

    invalidateVertexInput(): void {
        this.vertexEpoch = -1;
    }

    clearTextureMru(): void {
        this.textureGroups.clearMru();
    }

    private resolveVertexInput(gl: WebGpuGL, gpu: GpuDevice, pointers: ArrayPointer[], data: Uint8Array | undefined, firstByte: number, count: number, indexBytes: number, element?: BufferObject, firstVertex?: number, baseVertex = 0): VertexInput {
        let active = 0;
        for (let i = 0; i < pointers.length; i++) {
            if (pointers[i].enabled) {
                active |= 1 << i;
            }
        }
        let slots = this.slotLists[active];
        if (slots === undefined) {
            slots = [];
            for (let i = 0; i < pointers.length; i++) {
                if (active & (1 << i)) {
                    slots.push(i);
                }
            }
            this.slotLists[active] = slots;
        }
        const previous = this.lastInput;
        // Models can replace their position stream independently of colour, normals and UVs.
        // Mix active mask and UV0 stride into a 64-slot cache so lit and unlit layouts do not collide.
        const cacheSlot = (13 * (pointers[0].stride >>> 2) + 5 * (pointers[1].stride >>> 2) + 3 * (pointers[2].stride >>> 2) + (pointers[3].stride >>> 2) + 17 * active) & 63;
        const plan = this.vertexInputs[cacheSlot];
        if (plan?.slots === slots) {
            let i = 0;
            for (; i < slots.length; i++) {
                const pointer = pointers[slots[i]];
                const attr = plan.attributes[i];
                const binding = plan.buffers[plan.bindingOf[i]];
                const format = pointer.directFormat;
                if (pointer.client !== null || pointer.buffer !== pointers[binding.firstSlot].buffer || pointer.offset !== attr.offset || (pointer.stride || attr.bytes) !== attr.stride || format !== attr.format) {
                    break;
                }
            }
            if (i === slots.length) {
                if (previous && previous !== plan) {
                    clearVertexHandles(previous);
                }
                this.lastInput = plan;
                const singleBinding = plan.bufferCount === 1;
                for (i = 0; i < plan.bufferCount; i++) {
                    const binding = plan.buffers[i];
                    const name = pointers[binding.firstSlot].buffer;
                    const stored = gl.getBuffer(name);
                    if (!stored) {
                        throw new GlUnsupported('indexed vertex attribute ' + binding.firstSlot + ' has no backing store');
                    }
                    const align = singleBinding && binding.stride > 4 && binding.stride <= 64 ? binding.stride : 4;
                    const slice = (this.bufferSlice = gl.realizeBufferSlice(stored, this.bufferSlice, align));
                    binding.name = name;
                    binding.buffer = slice.buffer;
                    binding.baseOffset = slice.offset;
                    binding.offset = slice.offset + binding.pointerOffset;
                }
                this.vertexEpoch = gpu.epoch;
                return plan;
            }
        }
        let input = this.workInput;
        input.slots = slots;
        let unchanged = previous !== undefined && previous.slots === slots;
        let allVbo = true;
        this.indexRange.set(data, firstByte, count, element, indexBytes, firstVertex, baseVertex);
        for (let i = 0; i < slots.length; i++) {
            const p = pointers[slots[i]];
            if (p.client && gl.getBuffer(p.buffer) === undefined) {
                includeClientPointer(this.clientBuffers, p.client, p, this.indexRange.highestVertex());
            }
        }
        for (let i = 0; i < slots.length; i++) {
            const slot = slots[i];
            const a = this.attribute(gl, gpu, pointers[slot], slot, input.attributes[i]);
            input.attributes[i] = a;
            if (a.name === undefined) {
                allVbo = false;
            }
            if (unchanged && previous) {
                const old = previous.attributes[i];
                const binding = previous.buffers[previous.bindingOf[i]];
                unchanged = a.buffer === binding.buffer && a.baseOffset === binding.baseOffset && a.name === binding.name && a.offset === old.offset && a.stride === old.stride && a.format === old.format && a.bytes === old.bytes;
            }
        }
        if (unchanged && previous) {
            clearVertexHandles(input);
            input = previous;
        } else {
            updateVertexInput(input, previous, this.formats, active);
            if (previous) {
                clearVertexHandles(previous);
            }
            if (allVbo) {
                this.workInput = plan ?? emptyVertexInput();
                this.vertexInputs[cacheSlot] = input;
                // Only the active bindings own handles. The cached attributes are descriptors.
                for (let i = 0; i < slots.length; i++) {
                    input.attributes[i].buffer = null;
                }
            } else {
                this.workInput = this.clientInput;
                this.clientInput = input;
            }
            this.lastInput = input;
        }
        // Consecutive material groups in one model refer to the same aligned VBOs. Client arrays
        // and repacked attributes depend on the indexed range and must be resolved on every draw.
        this.vertexEpoch = allVbo ? gpu.epoch : -1;
        return input;
    }

    private drawElements(
        gl: WebGpuGL,
        host: WebGpuGLHost,
        count: number,
        firstVertex: number,
        elemByteOffset: number,
        clientIndices: Buffer | Uint8Array | null | undefined,
        indexBytes: number,
        topology: GPUPrimitiveTopology,
        baseVertex: number,
        overrideElement?: BufferObject
    ): void {
        const { state: s } = gl,
            gpu = host.gpu,
            target = host.targets();
        const flags = s.enabled.mask;
        if (flags & ServerFlag.FragmentProgram) {
            throw new GlUnsupported('indexed ARB fragment program');
        }
        const program = gl.translatedProgram();
        if (program === undefined) {
            return;
        }
        if (flags & ServerFlag.Cull && s.cullFaceMode === E.GL_FRONT_AND_BACK) {
            return;
        }
        const v = s.viewport,
            x = v[0],
            y = v[1],
            w = v[2],
            h = v[3],
            sc = s.scissor;
        const scissor = (flags & ServerFlag.Scissor) !== 0;
        const x0 = scissor ? Math.max(x, sc[0]) : x,
            y0 = scissor ? Math.max(y, sc[1]) : y;
        const x1 = scissor ? Math.min(x + w, sc[0] + sc[2]) : x + w,
            y1 = scissor ? Math.min(y + h, sc[1] + sc[3]) : y + h;
        // Draw sprites and glyphs on the client's pixel grid. Magnifying an atlas quad before sampling lets
        // adjacent texels bleed into its edges. The logical layer holds premultiplied colour and coverage, so
        // it needs all RGB channels even for an RGB-only back buffer. Fixed-function minimap rotations use
        // the display grid, while MinimapBuilder's scaled scenery can still be read back at one pixel per GL pixel.
        const ui =
            (target.scaleX > 1.001 || target.scaleY > 1.001) &&
            (flags & ServerFlag.Depth) === 0 &&
            !s.alphaToCoverageEnabled(target.sampleCount) &&
            (s.colorMask === 15 || (s.colorMask === 7 && target.alphaBits === 0)) &&
            ((flags & ServerFlag.Blend) === 0 || (s.blendSrc === E.GL_SRC_ALPHA && s.blendDst === E.GL_ONE_MINUS_SRC_ALPHA && s.blendOp === 'add' && (!s.separateAlpha || target.alphaBits === 0))) &&
            (program === null
                ? !(s.linearlyMagnified(0) && s.modelviewRotated())
                : !target.bottomUp && target.alphaBits === 0 && program.screenSprite?.(s) === true);
        const rect = ui
            ? glBoxToRect(x0, y0, x1 - x0, y1 - y0, target.logicalWidth, target.logicalHeight, this.clipRect, target.bottomUp)
            : glLogicalBoxToRect(x0, y0, x1 - x0, y1 - y0, target.scaleX, target.scaleY, target.width, target.height, this.clipRect, target.bottomUp);
        if (!rect) {
            return;
        }
        const clipX = rect.x,
            clipY = rect.y,
            clipWidth = rect.width,
            clipHeight = rect.height;

        const element = overrideElement ?? gl.boundElementBuffer ?? undefined;
        let indexBuffer: GPUBuffer | undefined,
            indexOffset = 0,
            data: Uint8Array | undefined,
            firstByte = 0;
        const indexLength = count * indexBytes;
        const useElementOffset = firstVertex < 0 && clientIndices === undefined;
        if (useElementOffset) {
            if (!element) {
                throw new GlUnsupported('indexed draw offset without an element buffer');
            }
            const offset = elemByteOffset;
            if (!Number.isSafeInteger(offset) || offset < 0 || offset + indexLength > element.byteLength) {
                throw new RangeError('indexed draw exceeds element store');
            }
            firstByte = offset;
            if ((offset & (indexBytes - 1)) === 0) {
                const slice = (this.bufferSlice = gl.realizeBufferSlice(element, this.bufferSlice));
                indexBuffer = slice.buffer;
                indexOffset = slice.offset + offset;
            } else {
                const uploaded = (this.indexSlice = this.upload(gpu, element.data.subarray(offset, offset + indexLength), 4, this.indexSlice));
                indexBuffer = uploaded.buffer;
                indexOffset = uploaded.offset;
            }
        } else if (firstVertex < 0) {
            if (clientIndices === null || clientIndices === undefined) {
                throw new GlUnsupported('indexed draw without client index storage');
            }
            if (clientIndices instanceof Uint8Array) {
                if (clientIndices.byteLength < indexLength) {
                    throw new RangeError('indexed draw exceeds element store');
                }
                data = clientIndices.byteLength === indexLength ? clientIndices : clientIndices.subarray(0, indexLength);
            } else {
                const start = clientIndices.position();
                const available = bufferByteView(clientIndices, start, clientIndices.limit());
                if (available.byteLength < indexLength) {
                    throw new RangeError('indexed draw exceeds element store');
                }
                data = available.subarray(0, indexLength);
            }
            const uploaded = (this.indexSlice = this.upload(gpu, data, 4, this.indexSlice));
            indexBuffer = uploaded.buffer;
            indexOffset = uploaded.offset;
        }
        const textures = this.drawTextures;
        let stageMask = 0;
        let resourceCount = 0;
        let sampledColor: GPUTexture | undefined;
        const fixed = this.pointers ??= [s.vertexArray, s.colorArray, s.normalArray, ...s.texCoordArrays.slice(0, 3)];
        let pointers = fixed;
        const attributes = program?.vertex.attributes;
        if (attributes?.size) {
            let linked = this.programPointers.get(attributes);
            if (!linked) {
                linked = fixed.slice();
                for (const [slot, index] of attributes) {
                    linked[slot] = s.genericArrays[index];
                }
                this.programPointers.set(attributes, linked);
            }
            pointers = linked;
        }
        if (pointers !== this.activePointers) {
            this.invalidateVertexInput();
            this.activePointers = pointers;
        }
        const unitLimit = s.unitCount < 3 ? s.unitCount : 3;
        // A program's fragment stage samples its samplers' units whatever is enabled there.
        const samplers = program?.fragment?.samplers;
        for (let i = 0; i < unitLimit; i++) {
            const tex = samplers === undefined ? gl.effectiveTexture(i) : gl.samplerTexture(i, samplers.get(i));
            if (!tex) {
                continue;
            }
            const dimension = tex.viewDim as IndexedStage['dimension'];
            const format = tex.level0Base || requireNonNull(tex.baseImage()).base;
            let stage = this.stageByUnit[i];
            if (stage === undefined) {
                stage = { unit: i, target: tex.target, dimension, format, env: s.units[i].env };
                this.stageByUnit[i] = stage;
            } else {
                stage.target = tex.target;
                stage.dimension = dimension;
                stage.format = format;
            }
            stageMask |= 1 << i;
            const storage = gl.realizeTexture(tex);
            // An in-place post-process can read the same scene on multiple sampler units.
            textures[resourceCount++] = tex.renderAttachment && storage === target.backTexture
                ? (sampledColor ??= target.colorForSampling(ui))
                : storage;
            textures[resourceCount++] = tex.sampler(gpu);
        }
        // At most three texture units. Reuse their ordered stage lists when models alternate
        // between textured and untextured faces; leave resource slots available for the next draw.
        let stages = this.stagesByMask[stageMask];
        if (stages === undefined) {
            stages = [];
            for (let unit = 0; unit < this.stageByUnit.length; unit++) {
                if (stageMask & (1 << unit)) {
                    stages.push(this.stageByUnit[unit]);
                }
            }
            this.stagesByMask[stageMask] = stages;
        }
        const input =
            this.lastInput && this.vertexEpoch === gpu.epoch
                ? this.lastInput
                : this.resolveVertexInput(gl, gpu, pointers, data, firstByte, count, indexBytes, useElementOffset && elemByteOffset >= 0 ? element : undefined, firstVertex >= 0 ? firstVertex : undefined, baseVertex);
        const slots = input.slots;
        let variants = ui || target.format === COLOR_FORMAT ? input.variants : variant(input.variants, target.format);
        if (ui) {
            variants = variant(variants, -192);
        } else if (!target.hasDepth) {
            variants = variant(variants, -193);
        }
        const sampleCount = ui ? 1 : target.sampleCount,
            alphaBits = ui ? 8 : target.alphaBits;
        if (program !== null) {
            // The program, and the texture coordinate set each Direct3D fixed-function stage reads.
            let key = program.key;
            if (program.vertex.direct3D) {
                for (const stage of stages) {
                    key += ',' + s.units[stage.unit].coordinateIndex;
                }
            }
            variants = variant(variants, key);
        }
        const strip = topology === 'line-strip' || topology === 'triangle-strip';
        if (topology !== 'triangle-list') {
            const type = topology === 'point-list' ? 0 : topology === 'line-list' ? 1 : topology === 'line-strip' ? 2 : 3;
            variants = variant(variants, -160 - type * 2 - Number(strip && indexBytes === 4));
        }
        const choice = pipelineChoice(variants, s, stages, this.combinerIds, program, sampleCount, alphaBits);
        const device = gpu.device;
        let block = this.unlit;
        if (program !== null) {
            const floats = program.registers.length;
            // D3D vertex shaders read their constant registers; only GL programs can read the GL matrices.
            const blocks = program.vertex.direct3D ? this.direct3DUniforms : this.translated;
            let uniforms = blocks.get(floats);
            if (!uniforms) {
                uniforms = new DrawUniforms(floats, program.vertex.direct3D ? 0 : TRANSFORM_BYTES);
                blocks.set(floats, uniforms);
            }
            block = uniforms;
        } else if (flags & ServerFlag.Lighting) {
            block = this.lit;
        }
        const size = block.values.byteLength;
        let cached = choice.pipeline;
        if (!cached) {
            const prepared = this.prepare(device, s, slots, stages, block, vertexLayouts(input), sampleCount, alphaBits, program, ui ? COLOR_FORMAT : target.format, topology, strip ? (indexBytes === 2 ? 'uint16' : 'uint32') : undefined, ui, target.hasDepth);
            cached = { value: device.createRenderPipeline(prepared.descriptor), textureLayout: prepared.textureLayout, inputs: prepared.inputs };
            choice.pipeline = cached;
        }
        // Stage collection above initialized both resources for every active stage.
        this.textureGroups.syncGpu(gpu);
        const textureGroup = this.textureGroups.get(device, cached.textureLayout, stages, textures as (GPUTexture | GPUSampler)[]);
        const registers = program?.registers;
        const lightMask = cached.inputs.lit ? flags & (255 * ServerFlag.Light0) : 0;
        // A program's packed GL state can include the projection, which has a version of its own.
        const stateChanged =
            block.revision !== s.uniformRevision ||
            block.inputs !== cached.inputs ||
            block.width !== target.logicalWidth ||
            block.height !== target.logicalHeight ||
            block.bottomUp !== target.bottomUp ||
            block.registers !== registers ||
            block.lightMask !== lightMask ||
            (program?.pack !== undefined && block.projectionVersion !== s.projectionVersion);
        const changed = stateChanged || block.projectionVersion !== s.projectionVersion;
        if (changed) {
            // A failed upload can leave the staging block partially refreshed. Force a complete
            // refresh on retry before publishing a revision and reusing its immutable GPU slot.
            block.revision = -1;
            projectionUniform(block, s);
            if (stateChanged) {
                program?.pack?.(s);
                uniforms(block.values, s, cached.inputs, target.logicalWidth, target.logicalHeight, registers, target.bottomUp);
            }
        }
        let uniform: Slice | undefined;
        if (block.slotEpoch === gpu.epoch && block.activeSlot >= 0) {
            if (!changed) {
                uniform = block.slotSlices[block.activeSlot];
            } else {
                const compareLen = stateChanged ? block.words.length : 48;
                if (block.matchesSlot(block.activeSlot, compareLen)) {
                    uniform = block.slotSlices[block.activeSlot];
                } else if (block.fullInitialized && block.slotCount > 1) {
                    const hash = block.computeHash();
                    const fullLen = block.words.length;
                    for (let k = 0; k < block.slotCount; k++) {
                        if (k !== block.activeSlot && block.slotHash[k] === hash && block.matchesSlot(k, fullLen)) {
                            block.activeSlot = k;
                            uniform = block.slotSlices[k];
                            break;
                        }
                    }
                }
            }
        }
        if (uniform === undefined) {
            if (block.slotEpoch !== gpu.epoch) {
                block.slotEpoch = gpu.epoch;
                block.slotCount = 0;
                block.slotCursor = 0;
                block.activeSlot = -1;
            }
            const next = block.slotCount < UNIFORM_SLOTS ? block.slotCount++ : (block.slotCursor = (block.slotCursor + 1) & 3);
            uniform = this.upload(gpu, block.bytes, gpu.uniformOffsetAlignment, block.slotSlices[next]);
            block.slotSlices[next] = uniform;
            block.slotWords[next].set(block.words);
            block.slotHash[next] = block.computeHash();
            block.activeSlot = next;
            block.fullInitialized = true;
        }
        if (changed) {
            block.revision = s.uniformRevision;
            block.inputs = cached.inputs;
            block.registers = registers;
            block.lightMask = lightMask;
            block.width = target.logicalWidth;
            block.height = target.logicalHeight;
            block.bottomUp = target.bottomUp;
        }
        const transform = block.transformBindingBytes ? this.transformFor(gpu, s, cached.inputs.normal) : undefined;
        const transformBuffer = transform?.buffer ?? uniform.buffer;
        let transformOffset = transform?.offset ?? -1;
        let firstInstance = 0;
        if (block.transformBindingBytes === TRANSFORM_PAGE_BYTES) {
            // The fixed-function draw has one instance. Its index selects this model's two matrices
            // within the currently bound page, including when the upload stream crosses a page.
            const withinPage = transformOffset % TRANSFORM_PAGE_BYTES;
            firstInstance = withinPage / TRANSFORM_BYTES;
            transformOffset -= withinPage;
        }
        let group = block.lastGroupBuffer === uniform.buffer && block.lastTransformBuffer === transformBuffer ? block.lastGroup : block.groups.get(uniform.buffer)?.get(transformBuffer);
        if (!group) {
            const entries: GPUBindGroupEntry[] = [{ binding: 0, resource: { buffer: uniform.buffer, size } }];
            if (transform) {
                entries.push({ binding: 1, resource: { buffer: transform.buffer, size: block.transformBindingBytes } });
            }
            group = device.createBindGroup({ layout: this.uniformLayout(device, block), entries });
            let byTransform = block.groups.get(uniform.buffer);
            if (byTransform === undefined) {
                byTransform = new WeakMap();
                block.groups.set(uniform.buffer, byTransform);
            }
            byTransform.set(transformBuffer, group);
        }
        block.lastGroupBuffer = uniform.buffer;
        block.lastTransformBuffer = transformBuffer;
        block.lastGroup = group;

        const pass = ui ? target.uiCurrentPass() : target.currentPass();
        const passEpoch = target.passEpoch ?? -1;
        if (pass !== this.lastPass || passEpoch !== this.lastPassEpoch || passEpoch < 0) {
            this.lastPass = pass;
            this.lastPassEpoch = passEpoch;
            this.lastPipeline = undefined;
            this.lastGroup0 = undefined;
            this.lastGroup1 = undefined;
            this.lastUniformOffset = -1;
            this.lastTransformOffset = -1;
            this.lastVb0 = undefined;
            this.lastVb0Offset = -1;
            this.lastVb1 = undefined;
            this.lastVb1Offset = -1;
            this.lastIb = undefined;
            this.lastIbFormat = undefined;
            this.lastScX = -1;
            this.lastScY = -1;
            this.lastScW = -1;
            this.lastScH = -1;
        }
        if (this.lastPipeline !== cached.value) {
            pass.setPipeline(cached.value);
            this.lastPipeline = cached.value;
        }
        if (this.lastGroup0 !== textureGroup) {
            pass.setBindGroup(0, textureGroup);
            this.lastGroup0 = textureGroup;
        }
        if (this.lastGroup1 !== group || this.lastUniformOffset !== uniform.offset || this.lastTransformOffset !== transformOffset) {
            if (transform) {
                pass.setBindGroupOffsets(1, group, uniform.offset, transformOffset);
            } else {
                pass.setBindGroup(1, group, uniform.offset);
            }
            this.lastGroup1 = group;
            this.lastUniformOffset = uniform.offset;
            this.lastTransformOffset = transformOffset;
        }
        let drawBaseVertex = baseVertex;
        let drawFirstVertex = firstVertex;
        const bufferCount = input.bufferCount;
        if (bufferCount === 1) {
            const b0 = input.buffers[0];
            const vb0 = b0.buffer;
            if (vb0 === null) {
                throw new Error('WebGpuGL: missing vertex buffer');
            }
            let vb0Off = b0.offset;
            if (vb0Off !== 0 && b0.stride > 0 && vb0Off % b0.stride === 0) {
                const delta = vb0Off / b0.stride;
                if (drawFirstVertex >= 0) {
                    const nextFirst = drawFirstVertex + delta;
                    if (nextFirst <= 0xffffffff) {
                        drawFirstVertex = nextFirst;
                        vb0Off = 0;
                    }
                } else {
                    const nextBase = drawBaseVertex + delta;
                    if (nextBase >= -2147483648 && nextBase <= 2147483647) {
                        drawBaseVertex = nextBase;
                        vb0Off = 0;
                    }
                }
            }
            if (this.lastVb0 !== vb0 || this.lastVb0Offset !== vb0Off) {
                pass.setVertexBuffer(0, vb0, vb0Off);
                this.lastVb0 = vb0;
                this.lastVb0Offset = vb0Off;
            }
        } else if (bufferCount === 2) {
            const b0 = input.buffers[0];
            const vb0 = b0.buffer;
            if (vb0 === null) {
                throw new Error('WebGpuGL: missing vertex buffer');
            }
            if (this.lastVb0 !== vb0 || this.lastVb0Offset !== b0.offset) {
                pass.setVertexBuffer(0, vb0, b0.offset);
                this.lastVb0 = vb0;
                this.lastVb0Offset = b0.offset;
            }
            const b1 = input.buffers[1];
            const vb1 = b1.buffer;
            if (vb1 === null) {
                throw new Error('WebGpuGL: missing vertex buffer');
            }
            if (this.lastVb1 !== vb1 || this.lastVb1Offset !== b1.offset) {
                pass.setVertexBuffer(1, vb1, b1.offset);
                this.lastVb1 = vb1;
                this.lastVb1Offset = b1.offset;
            }
        } else {
            for (let i = 0; i < bufferCount; i++) {
                const bi = input.buffers[i];
                const vbi = bi.buffer;
                if (vbi === null) {
                    throw new Error('WebGpuGL: missing vertex buffer');
                }
                pass.setVertexBuffer(i, vbi, bi.offset);
            }
            this.lastVb0 = undefined;
            this.lastVb1 = undefined;
        }
        const vpW = ui ? target.logicalWidth : target.width,
            vpH = ui ? target.logicalHeight : target.height;
        if (flags & ServerFlag.Blend) {
            pass.setBlendConstant(s);
        }
        pass.setViewport(0, 0, vpW, vpH, Math.min(s.depthNear, s.depthFar), Math.max(s.depthNear, s.depthFar));
        if (this.lastScX !== clipX || this.lastScY !== clipY || this.lastScW !== clipWidth || this.lastScH !== clipHeight) {
            pass.setScissorRect(clipX, clipY, clipWidth, clipHeight);
            this.lastScX = clipX;
            this.lastScY = clipY;
            this.lastScW = clipWidth;
            this.lastScH = clipHeight;
        }
        if (drawFirstVertex >= 0) {
            pass.draw(count, drawFirstVertex, firstInstance);
        } else {
            if (indexBuffer === undefined) {
                throw new Error('WebGpuGL: missing index buffer');
            }
            const fmt: GPUIndexFormat = indexBytes === 2 ? 'uint16' : 'uint32';
            if (this.lastIb !== indexBuffer || this.lastIbFormat !== fmt) {
                pass.setIndexBuffer(indexBuffer, fmt);
                this.lastIb = indexBuffer;
                this.lastIbFormat = fmt;
            }
            pass.drawIndexed(count, indexBytes === 2 ? indexOffset >>> 1 : indexOffset >>> 2, drawBaseVertex, firstInstance);
        }
    }

    dispose(gpu: GpuDevice | undefined): void {
        this.generation++;
        this.warming = undefined;
        for (const buffer of this.chunks) {
            if (gpu) {
                gpu.retire(buffer);
            } else {
                buffer.destroy();
            }
        }
        this.chunks.length = 0;
        this.bufferSlice = undefined;
        this.repackSlice = undefined;
        this.indexSlice = undefined;
        this.transformSlice = undefined;
        this.transformEpoch = -1;
        this.transformVersion = -1;
        this.textureGroups.dispose();
        this.epoch = -1;
        this.chunk = 0;
        this.offset = 0;
        this.vertexEpoch = -1;
        this.lastPass = undefined;
        this.lastPassEpoch = -1;
        this.lastPipeline = undefined;
        this.lastGroup0 = undefined;
        this.lastGroup1 = undefined;
        this.lastUniformOffset = -1;
        this.lastTransformOffset = -1;
        this.lastVb0 = undefined;
        this.lastVb0Offset = -1;
        this.lastVb1 = undefined;
        this.lastVb1Offset = -1;
        this.lastIb = undefined;
        this.lastIbFormat = undefined;
        this.unlit.reset();
        this.lit.reset();
        this.translated.clear();
        this.direct3DUniforms.clear();
        this.formats.next?.clear();
        this.formats.lastKey = undefined;
        this.formats.lastChild = undefined;
        this.formats.lastTextured = undefined;
        this.formats.lastUntextured = undefined;
        this.combinerIds.clear();
        this.combinerIds = new Map();
        this.modules.clear();
        this.textureLayouts.clear();
        this.uniformInputs.clear();
        this.lastInput = undefined;
        this.vertexInputs.length = 0;
        this.workInput = emptyVertexInput();
        this.clientInput = emptyVertexInput();
        this.drawTextures.length = 0;
        this.clientBuffers.clear();
        this.clientUploads = new WeakMap();
        this.pointers = undefined;
    }
}

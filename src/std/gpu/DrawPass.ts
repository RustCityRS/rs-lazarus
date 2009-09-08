// Copied by rs-lazarus from its std/src/gpu/DrawPass.ts into the RuneScape 2 (rev 561) client
// (built 2009-09-08), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E } from './GlEnums';
import type GlState from './GlState';

// A render pass keeps these WebGPU settings until another command changes them or the pass ends.
// All drawing into a drawable shares this state, including scissored clears and pixel transfers.

// Offsets and sizes are kept as plain numbers (NO_VALUE for an omitted one, NaN for nothing set
// yet), so each slot always holds the same kind of value.
const NO_VALUE = -1;
/** more than the vertex buffer and bind group slots WebGPU allows */
const SLOTS = 16;

export default class DrawPass {
    private pipeline?: GPURenderPipeline;
    private readonly groups: (GPUBindGroup | undefined)[] = new Array<GPUBindGroup | undefined>(SLOTS).fill(undefined);
    private readonly dynamicOffsets = new Float64Array(SLOTS).fill(NaN);
    private readonly secondOffsets = new Float64Array(SLOTS).fill(NaN);
    private readonly oneOffset = new Uint32Array(1);
    private readonly twoOffsets = new Uint32Array(2);
    private readonly vertices: (GPUBuffer | undefined)[] = new Array<GPUBuffer | undefined>(SLOTS).fill(undefined);
    private readonly vertexOffsets = new Float64Array(SLOTS).fill(NaN);
    private readonly vertexSizes = new Float64Array(SLOTS).fill(NaN);
    private index?: GPUBuffer;
    private indexFormat?: GPUIndexFormat;
    private indexOffset = NaN;
    private indexSize = NaN;
    private readonly blendConstant = new Float32Array(4).fill(NaN);
    private readonly viewport = new Float64Array(6).fill(NaN);
    private readonly scissor = new Float64Array(4).fill(NaN);
    private immediateCount = 0;
    private immediateEnd = 0;

    constructor(private readonly encoder: GPURenderPassEncoder) {
    }

    setPipeline(pipeline: GPURenderPipeline): void {
        if (this.pipeline === pipeline) {
            return;
        }
        this.flushImmediate();
        this.encoder.setPipeline(pipeline);
        this.pipeline = pipeline;
    }

    setBindGroup(slot: number, group: GPUBindGroup, offset?: number): void {
        const dynamicOffset = offset ?? NO_VALUE;
        if (this.groups[slot] === group && this.dynamicOffsets[slot] === dynamicOffset) {
            return;
        }
        this.flushImmediate();
        if (offset === undefined) {
            this.encoder.setBindGroup(slot, group);
        } else {
            this.oneOffset[0] = offset;
            this.encoder.setBindGroup(slot, group, this.oneOffset, 0, 1);
        }
        this.groups[slot] = group;
        this.dynamicOffsets[slot] = dynamicOffset;
        this.secondOffsets[slot] = NO_VALUE;
    }

    /** A bind group with two dynamic offsets (its first and second dynamic bindings). */
    setBindGroupOffsets(slot: number, group: GPUBindGroup, first: number, second: number): void {
        if (this.groups[slot] === group && this.dynamicOffsets[slot] === first && this.secondOffsets[slot] === second) {
            return;
        }
        this.flushImmediate();
        this.twoOffsets[0] = first;
        this.twoOffsets[1] = second;
        this.encoder.setBindGroup(slot, group, this.twoOffsets, 0, 2);
        this.groups[slot] = group;
        this.dynamicOffsets[slot] = first;
        this.secondOffsets[slot] = second;
    }

    setVertexBuffer(slot: number, buffer: GPUBuffer, offset: number, size?: number): void {
        const sizeValue = size ?? NO_VALUE;
        if (this.vertices[slot] === buffer && this.vertexOffsets[slot] === offset && this.vertexSizes[slot] === sizeValue) {
            return;
        }
        this.flushImmediate();
        // Leaving `size` out rather than passing `undefined` keeps the engine's fast call into
        // WebGPU, which takes only numbers and otherwise throws the caller's optimized code away.
        if (size === undefined) {
            this.encoder.setVertexBuffer(slot, buffer, offset);
        } else {
            this.encoder.setVertexBuffer(slot, buffer, offset, size);
        }
        this.vertices[slot] = buffer;
        this.vertexOffsets[slot] = offset;
        this.vertexSizes[slot] = sizeValue;
    }

    setIndexBuffer(buffer: GPUBuffer, format: GPUIndexFormat, offset = 0, size?: number): void {
        const sizeValue = size ?? NO_VALUE;
        if (this.index === buffer && this.indexFormat === format && this.indexOffset === offset && this.indexSize === sizeValue) {
            return;
        }
        this.flushImmediate();
        if (size === undefined) {
            this.encoder.setIndexBuffer(buffer, format, offset);
        } else {
            this.encoder.setIndexBuffer(buffer, format, offset, size);
        }
        this.index = buffer;
        this.indexFormat = format;
        this.indexOffset = offset;
        this.indexSize = sizeValue;
    }

    // OpenGL glBlendColor / WebGPU GPURenderPassEncoder.setBlendConstant.
    setBlendConstant(state: GlState): void {
        const { blendSrc, blendDst, blendSrcAlpha, blendDstAlpha, blendColor } = state;
        if (Math.max(blendSrc, blendDst, blendSrcAlpha, blendDstAlpha) < E.GL_CONSTANT_COLOR) {
            return;
        }
        const alphaRgb = blendSrc >= E.GL_CONSTANT_ALPHA || blendDst >= E.GL_CONSTANT_ALPHA;
        const a = blendColor[3], r = alphaRgb ? a : blendColor[0], g = alphaRgb ? a : blendColor[1], b = alphaRgb ? a : blendColor[2];
        const last = this.blendConstant;
        if (last[0] === r && last[1] === g && last[2] === b && last[3] === a) {
            return;
        }
        this.flushImmediate();
        this.encoder.setBlendConstant({ r, g, b, a });
        last.set([r, g, b, a]);
    }

    setViewport(x: number, y: number, w: number, h: number, min: number, max: number): void {
        const v = this.viewport;
        if (v[0] === x && v[1] === y && v[2] === w && v[3] === h && v[4] === min && v[5] === max) {
            return;
        }
        this.flushImmediate();
        this.encoder.setViewport(x, y, w, h, min, max);
        v[0] = x;
        v[1] = y;
        v[2] = w;
        v[3] = h;
        v[4] = min;
        v[5] = max;
    }

    setScissorRect(x: number, y: number, w: number, h: number): void {
        const r = this.scissor;
        if (r[0] === x && r[1] === y && r[2] === w && r[3] === h) {
            return;
        }
        this.flushImmediate();
        this.encoder.setScissorRect(x, y, w, h);
        r[0] = x;
        r[1] = y;
        r[2] = w;
        r[3] = h;
    }

    // Immediate triangles and lines contain complete primitives in a single vertex stream.
    // Successive glyphs commonly use the same atlas, pipeline and clip. Preserve vertex order
    // and submit the run before any effective pass state change or intervening draw.
    drawImmediate(buffer: GPUBuffer, offset: number, bytes: number, count: number): void {
        if (this.immediateCount === 0 || this.vertices[0] !== buffer || this.immediateEnd !== offset) {
            this.flushImmediate();
            this.setVertexBuffer(0, buffer, offset);
        }
        this.immediateEnd = offset + bytes;
        this.immediateCount += count;
    }

    private flushImmediate(): void {
        if (this.immediateCount !== 0) {
            this.encoder.draw(this.immediateCount);
            this.immediateCount = 0;
        }
    }

    draw(count: number, firstVertex = 0, firstInstance = 0): void {
        this.flushImmediate();
        this.encoder.draw(count, 1, firstVertex, firstInstance);
    }

    drawIndexed(count: number, firstIndex: number, baseVertex = 0, firstInstance = 0): void {
        this.flushImmediate();
        this.encoder.drawIndexed(count, 1, firstIndex, baseVertex, firstInstance);
    }

    end(): void {
        this.flushImmediate();
        this.encoder.end();
    }
}

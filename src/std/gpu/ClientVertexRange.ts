// Copied by rs-lazarus from its std/src/gpu/ClientVertexRange.ts into the RuneScape 2 (rev 563)
// client (built 2009-09-15), decompiled to TypeScript on 2026-12-28. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type Buffer from '../java/nio/Buffer';
import { bufferElementSize } from '../java/nio/BufferBytes';
import type { ArrayPointer } from './GlState';

// OpenGL captures a client pointer's byte address when the pointer is specified. DrawElements may
// later read up to the last component of its highest indexed vertex, leaving the array cursor untouched.
export interface ClientVertexRange {
    start: number;
    end: number;
}

// Client arrays can change between draws. Keep the last uploaded range in CPU memory
// for comparison. Reading a MAP_WRITE page byte by byte can stall on every load.
export class ClientVertexSnapshot {
    private bytes = new Uint8Array(0);
    private start = 0;
    private length = 0;

    capture(source: Uint8Array): void {
        this.start = source.byteOffset;
        this.length = source.byteLength;
        if (this.bytes.length < this.length) {
            this.bytes = new Uint8Array(Math.max(this.length, this.bytes.length * 2));
        }
        this.bytes.set(source);
    }

    /** Byte offset in the previous upload, or -1 when a fresh GPU slice is needed. */
    offsetOf(source: Uint8Array, range: ClientVertexRange): number {
        const offset = source.byteOffset + range.start - this.start;
        if (offset < 0 || (offset & 3) !== 0 || offset + range.end - range.start > this.length) return -1;
        for (let i = range.start, j = offset; i < range.end; i++, j++) {
            if (source[i] !== this.bytes[j]) return -1;
        }
        return offset;
    }
}

interface DrawRange extends ClientVertexRange {
    source?: Buffer;
    gpu?: GPUBuffer;
    offset: number;
}

// One entry per distinct NIO store in the six client array slots. Records are reused across
// draws. Their NIO and GPU references are released by the renderer's draw finally block.
export class ClientVertexRanges {
    private readonly entries: DrawRange[] = [];
    size = 0;

    get(source: Buffer): DrawRange | undefined {
        for (let i = 0; i < this.size; i++) {
            if (this.entries[i].source === source) {
                return this.entries[i];
            }
        }
        return undefined;
    }

    add(source: Buffer, start: number, end: number): void {
        let entry = this.entries[this.size];
        if (entry === undefined) {
            entry = { start, end, offset: 0 };
            this.entries.push(entry);
        }
        entry.source = source;
        entry.start = start;
        entry.end = end;
        this.size++;
    }

    clear(): void {
        for (let i = 0; i < this.size; i++) {
            const entry = this.entries[i];
            entry.source = undefined;
            entry.gpu = undefined;
        }
        this.size = 0;
    }
}

export function includeClientPointer(ranges: Map<Buffer, ClientVertexRange> | ClientVertexRanges, buffer: Buffer, pointer: ArrayPointer, highest: number): void {
    const elementBytes = bufferElementSize(buffer);
    const start = pointer.offset + pointer.clientPosition * elementBytes;
    const componentBytes = pointer.componentBytes;
    const width = pointer.size * componentBytes;
    const stride = pointer.stride || width;
    const end = start + highest * stride + width;
    if (start < 0 || end > buffer.capacity() * elementBytes) throw new RangeError('indexed draw exceeds client vertex store');
    // These attributes are repacked individually into aligned float4 values. They consume no shared GPU slice.
    if (start & 3 || stride & 3 || pointer.directFormat === undefined) return;
    const range = ranges.get(buffer);
    if (range === undefined) {
        if (ranges instanceof ClientVertexRanges) ranges.add(buffer, start, end);
        else ranges.set(buffer, { start, end });
    } else {
        range.start = Math.min(range.start, start);
        range.end = Math.max(range.end, end);
    }
}

// Copied by rs-lazarus from its std/src/gpu/gl/client-arrays.ts into the RuneScape 2 (rev 574)
// client (built 2009-11-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import Buffer from '../../java/nio/Buffer';
import { bufferByteView, bufferElementSize } from '../../java/nio/BufferBytes';
import { GLX as E } from '../GlEnums';
import { vertexComponentBytes } from '../GlState';
import { GlControl } from './render-abi';
import { GlCommandWriter, GlStorageRef } from './render-codec';

interface Storage { readonly id: number; readonly buffer: Buffer; refs: number; start: number; end: number }
interface Pointer { readonly storage: Storage; readonly position: number; readonly stride: number; readonly width: number }
const VERTEX = 0, NORMAL = 1, COLOR = 2, TEXCOORD = 3, ATTRIB = 32;
const INDICES_PER_BLOCK = 32;

/** glDrawElements with GL_UNSIGNED_SHORT can address only the vertices named by the submitted indices. */
class ElementIndexBounds {
    private readonly bounds: Uint16Array;

    /** Retains two bounds per block of uploaded indices so the page can release the original bytes. */
    constructor(bytes: Uint8Array | Int8Array, offset: number, private readonly size: number) {
        const count = Math.floor(size / 2);
        const view = new DataView(bytes.buffer, bytes.byteOffset + offset, size);
        this.bounds = new Uint16Array(Math.ceil(count / INDICES_PER_BLOCK) * 2);
        for (let first = 0, block = 0; first < count; first += INDICES_PER_BLOCK) {
            const end = Math.min(first + INDICES_PER_BLOCK, count);
            let low = 0xffff, high = 0;
            for (let i = first; i < end; i++) {
                const index = view.getUint16(i * 2, true);
                low = Math.min(low, index);
                high = Math.max(high, index);
            }
            this.bounds[block++] = low;
            this.bounds[block++] = high;
        }
    }

    /** Includes whole boundary blocks when GL draws just part of an element buffer. */
    range(offset: number, count: number): [number, number] | null {
        const end = offset + count * 2;
        if (offset < 0 || offset % 2 !== 0 || end > this.size) {
            return null;
        }
        const firstBlock = Math.floor(offset / (2 * INDICES_PER_BLOCK));
        const endBlock = Math.ceil(end / (2 * INDICES_PER_BLOCK));
        let low = 0xffff, high = 0;
        for (let i = firstBlock * 2; i < endBlock * 2; i += 2) {
            low = Math.min(low, this.bounds[i]);
            high = Math.max(high, this.bounds[i + 1]);
        }
        return [low, high];
    }
}

/** GL receives bytes in native order, including for indices addressed through a Java NIO view. */
function indexRange(indices: Buffer, count: number, type: number): [number, number] | null {
    const width = type === E.GL_UNSIGNED_INT ? 4 : type === E.GL_UNSIGNED_SHORT ? 2 : type === E.GL_UNSIGNED_BYTE ? 1 : 0;
    const bytes = bufferByteView(indices, indices.position(), indices.limit());
    if (!width || count * width > bytes.byteLength) return null;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let first = Infinity, last = -1;
    for (let i = 0; i < count * width; i += width) {
        const index = width === 4 ? view.getUint32(i, true) : width === 2 ? view.getUint16(i, true) : bytes[i];
        first = Math.min(first, index);
        last = Math.max(last, index);
    }
    return [first, last];
}

export class GlClientArrays {
    private next = 1;
    private unit = 0;
    private readonly slots = new Map<number, Pointer>();
    private readonly enabled = new Set<number>();
    private readonly storage = new Map<Buffer, Storage>();
    private arrayBuffer = 0;
    private elementBuffer = 0;
    private readonly elementBounds = new Map<number, ElementIndexBounds>();

    /** JOGL and jaggl array pointers latch a position at gl*Pointer and read mutable client bytes at draw time. */
    constructor(private readonly context: number, private readonly writer: GlCommandWriter) {
    }

    /** Tracks glBindBuffer, glBufferData, glBufferSubData and glDeleteBuffers in submission order. */
    bufferCall(name: string, a: IArguments): void {
        const target = a[0];
        if (name === 'glBindBufferARB') {
            if (target === E.GL_ARRAY_BUFFER) {
                this.arrayBuffer = a[1];
            }
            if (target === E.GL_ELEMENT_ARRAY_BUFFER) {
                this.elementBuffer = a[1];
            }
            return;
        }
        if (name === 'glDeleteBuffersARB') {
            const ids = a[1] as Int32Array | null, offset = a[2], count = a[0];
            if (!ids || offset < 0 || offset + count > ids.length) {
                return;
            }
            for (let i = offset; i < offset + count; i++) {
                const id = ids[i];
                this.elementBounds.delete(id);
                if (id === this.arrayBuffer) {
                    this.arrayBuffer = 0;
                }
                if (id === this.elementBuffer) {
                    this.elementBuffer = 0;
                }
            }
            return;
        }
        const id = target === E.GL_ARRAY_BUFFER ? this.arrayBuffer : target === E.GL_ELEMENT_ARRAY_BUFFER ? this.elementBuffer : 0;
        if (!id) {
            return;
        }
        // A write through either binding changes the same GL name. Fall back to the full vertex store
        // after a partial replacement, where the old and new bytes can form a different index.
        this.elementBounds.delete(id);
        if (target !== E.GL_ELEMENT_ARRAY_BUFFER || (name !== 'glBufferDataARB' && name !== 'glBufferDataARBBytes')) {
            return;
        }
        const size = a[1], source = a[2];
        if (a[a.length - 1] !== E.GL_STATIC_DRAW || source == null || size < 2) {
            return;
        }
        const bytes = source instanceof Buffer ? bufferByteView(source, source.position(), source.capacity()) : source;
        const offset = name === 'glBufferDataARBBytes' ? a[3] : 0;
        if (!(bytes instanceof Uint8Array || bytes instanceof Int8Array) || offset < 0 || offset + size > bytes.length) {
            return;
        }
        // Another thread could change shared upload bytes after the writer copied them into the FIFO.
        if (bytes.buffer instanceof SharedArrayBuffer) {
            return;
        }
        this.elementBounds.set(id, new ElementIndexBounds(bytes, offset, size));
    }

    /** The OpenGL client-state slot selected by glEnableClientState/glDisableClientState. */
    private slot(cap: number): number {
        switch (cap) {
            case E.GL_VERTEX_ARRAY:
                return VERTEX;
            case E.GL_NORMAL_ARRAY:
                return NORMAL;
            case E.GL_COLOR_ARRAY:
                return COLOR;
            case E.GL_TEXTURE_COORD_ARRAY:
                return TEXCOORD + this.unit;
            default:
                return -1;
        }
    }

    /** Keeps only stores still named by a pointer in this context. VBO offsets need no page-side vertex data. */
    private point(slot: number, store: Storage | undefined, position: number, stride: number, width: number): void {
        const old = this.slots.get(slot)?.storage;
        if (old && old !== store && --old.refs === 0) {
            this.storage.delete(old.buffer);
            this.writer.call(GlControl.DropStorage, this.context, [old.id]);
        }
        if (store) {
            if (store !== old) {
                store.refs++;
            }
            this.slots.set(slot, { storage: store, position, stride: stride || width, width });
        } else {
            this.slots.delete(slot);
        }
    }

    /** Mirrors pointer latching and the client texture selector. The draw itself still runs in the GL driver. */
    before(name: string, a: IArguments): void {
        switch (name) {
            case 'glClientActiveTexture':
                this.unit = a[0] - E.GL_TEXTURE0;
                return;
            case 'glEnableClientState':
                this.enabled.add(this.slot(a[0]));
                return;
            case 'glDisableClientState':
                this.enabled.delete(this.slot(a[0]));
                return;
            case 'setVertexAttribArray':
                if (a[1]) {
                    this.enabled.add(ATTRIB + a[0]);
                } else {
                    this.enabled.delete(ATTRIB + a[0]);
                }
                return;
            case 'glDrawArrays': case 'glDrawElements':
                if (this.slots.size) {
                    this.snapshot(name, a);
                }
                return;
        }
        const last = a.length - 1, ptr = a[last], stride = a[last - 1] as number;
        if (stride < 0) {
            return;
        }
        let store: Storage | undefined, position = 0;
        if (ptr instanceof Buffer) {
            store = this.storage.get(ptr);
            if (!store) {
                store = { id: this.next++, buffer: ptr, refs: 0, start: Infinity, end: 0 };
                this.storage.set(ptr, store);
            }
            const element = bufferElementSize(ptr);
            position = ptr.position() * element;
            a[last] = new GlStorageRef(store.id, ptr.capacity() * element, position);
        }
        if (name === 'glInterleavedArrays') {
            const colored = a[0] === E.GL_C4UB_V3F, step = stride || (colored ? 16 : 20);
            this.enabled.delete(NORMAL);
            this.enabled.delete(colored ? TEXCOORD + this.unit : COLOR);
            const other = colored ? COLOR : TEXCOORD + this.unit;
            this.enabled.add(VERTEX);
            this.enabled.add(other);
            this.point(other, store, position, step, colored ? 4 : 8);
            this.point(VERTEX, store, position + (colored ? 4 : 8), step, 12);
            return;
        }
        const slot = name === 'glVertexPointer' ? VERTEX : name === 'glNormalPointer' ? NORMAL :
            name === 'glColorPointer' ? COLOR : name === 'glTexCoordPointer' ? TEXCOORD + this.unit : ATTRIB + a[0];
        const attrib = name === 'glVertexAttribPointer';
        const type = a[slot === NORMAL ? 0 : attrib ? 2 : 1], size = slot === NORMAL ? 3 : a[attrib ? 1 : 0];
        const bytes = vertexComponentBytes(type);
        this.point(slot, store, position, stride, (size === E.GL_BGRA ? 4 : size) * bytes);
    }

    /** Copies each enabled interleaved allocation once, over the vertex range the draw can reference. */
    private snapshot(name: string, a: IArguments): void {
        let range: [number, number] | null = null;
        if (name === 'glDrawArrays') {
            if (a[2] <= 0 || a[1] < 0) {
                return;
            }
            range = [a[1], a[1] + a[2] - 1];
        } else {
            if (a[1] <= 0) {
                return;
            }
            if (a[3] instanceof Buffer) {
                range = indexRange(a[3], a[1], a[2]);
            } else if (typeof a[3] === 'bigint' && a[2] === E.GL_UNSIGNED_SHORT) {
                range = this.elementBounds.get(this.elementBuffer)?.range(Number(a[3]), a[1]) ?? null;
            }
        }
        for (const [slot, pointer] of this.slots) {
            if (!this.enabled.has(slot)) {
                continue;
            }
            const s = pointer.storage;
            s.start = Math.min(s.start, range ? pointer.position + range[0] * pointer.stride : 0);
            s.end = Math.max(s.end, range ? pointer.position + range[1] * pointer.stride + pointer.width : Infinity);
        }
        for (const s of this.storage.values()) {
            if (s.start < s.end) {
                const data = bufferByteView(s.buffer, 0, s.buffer.capacity()).subarray(s.start, s.end);
                if (data.length) {
                    this.writer.call(GlControl.UpdateStorage, this.context, [s.id, s.start, data]);
                }
                s.start = Infinity;
                s.end = 0;
            }
        }
    }
}

/** OpenGL 2.0 §5.4 captures client-array data at display-list compilation. Replaying a list uses its recorded data. */
export function usesClientArrays(name: string): boolean {
    return name.endsWith('Pointer') || name === 'glInterleavedArrays' || name === 'glClientActiveTexture' ||
        name === 'glEnableClientState' || name === 'glDisableClientState' || name === 'setVertexAttribArray' ||
        name === 'glDrawArrays' || name === 'glDrawElements';
}

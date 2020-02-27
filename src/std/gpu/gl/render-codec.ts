// Copied by rs-lazarus from its std/src/gpu/gl/render-codec.ts into the RuneScape 3 (rev 912)
// client (built 2020-02-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import Buffer from '../../java/nio/Buffer';
import ByteBuffer from '../../java/nio/ByteBuffer';
import ByteOrder from '../../java/nio/ByteOrder';
import FloatBuffer from '../../java/nio/FloatBuffer';
import { bufferByteView, bufferElementSize } from '../../java/nio/BufferBytes';
import { FIRST_GL, GlControl, glOps } from './render-abi';
import { GLException } from '../GlTypes';
import { vertexComponentBytes } from '../GlState';
import { CommandWriter, Control, RenderRing } from '../worker/ring';

// A call is [opcode, words, context, argc], then four words per argument, then the aligned byte payloads.
// Scalars travel without allocations. NIO pointers have a separate identity and latch their byte position.
const enum Tag { Void, Null, Number, Boolean, Long, Storage, String, I8, U8, I32, F32, NioBytes, NioFloats, Error }
const REPLY_HEADER = 16;
const enum ErrorKind { Other, Range, Type, Gl }
const align = (n: number) => Math.ceil(n / 4) * 4;

export class GlStorageRef {
    /** Identifies the worker copy of a Java vertex buffer at the byte position latched by gl*Pointer. */
    constructor(readonly id: number, readonly capacity: number, readonly position: number) {
    }
}

interface Block {
    readonly type: Tag;
    readonly data: Uint8Array;
    readonly limit?: number;
    readonly flags?: number;
}

/** Preserves Java UTF-16 code units for shader text, attribute names, and driver strings. */
function stringBytes(value: string): Uint8Array {
    const units = new Uint16Array(value.length);
    for (let i = 0; i < value.length; i++) units[i] = value.charCodeAt(i);
    return new Uint8Array(units.buffer);
}

/** Decodes the exact UTF-16 payload supplied to the GL call. */
function readString(bytes: Uint8Array): string {
    const units = new Uint16Array(bytes.buffer, bytes.byteOffset, bytes.length / 2);
    let value = '';
    for (let i = 0; i < units.length; i++) value += String.fromCharCode(units[i]);
    return value;
}

/** Borrows the Java array or NIO storage for an immediate snapshot or a synchronous copy-back. */
function blockFor(value: unknown, maxBytes?: number): Block {
    if (typeof value === 'string') return { type: Tag.String, data: stringBytes(value) };
    if (value instanceof Buffer) {
        const float = maxBytes === undefined && value instanceof FloatBuffer;
        const position = value.position(), size = bufferElementSize(value);
        const raw = bufferByteView(value, position, value.capacity());
        const data = maxBytes !== undefined && maxBytes >= 0 && maxBytes < raw.length ? raw.subarray(0, maxBytes) : raw;
        return { type: float ? Tag.NioFloats : Tag.NioBytes, data,
            limit: Math.min(data.length, (value.limit() - position) * size),
            flags: float ? Number(value.order() === ByteOrder.BIG_ENDIAN) | (Number(value.isReadOnly()) << 1) : 0 };
    }
    let type: Tag;
    if (value instanceof Int32Array) type = Tag.I32;
    else if (value instanceof Float32Array) type = Tag.F32;
    else if (value instanceof Int8Array) type = Tag.I8;
    else if (value instanceof Uint8Array) type = Tag.U8;
    else throw new TypeError('Unsupported OpenGL worker argument');
    return { type, data: new Uint8Array(value.buffer, value.byteOffset, value.byteLength) };
}

/** Recreates native-order arrays and Java buffer limits without retaining a view into the reusable FIFO. */
function unpack(type: Tag, data: Uint8Array, limit: number, flags: number): unknown {
    switch (type) {
        case Tag.String: return readString(data);
        case Tag.I8: return new Int8Array(data.buffer, data.byteOffset, data.byteLength);
        case Tag.U8: return data;
        case Tag.I32: return new Int32Array(data.buffer, data.byteOffset, data.length / 4);
        case Tag.F32: return new Float32Array(data.buffer, data.byteOffset, data.length / 4);
        case Tag.NioBytes: return ByteBuffer.wrap(data).limit(limit);
        case Tag.NioFloats: {
            const floats = ByteBuffer.wrap(data).order(flags & 1 ? ByteOrder.BIG_ENDIAN : ByteOrder.LITTLE_ENDIAN).asFloatBuffer().limit(limit / 4);
            return flags & 2 ? floats.asReadOnlyBuffer() : floats;
        }
        default: throw new Error('Invalid OpenGL argument type ' + type);
    }
}

export class GlCommandWriter extends CommandWriter {
    private readonly values: DataView;

    /** Shares the DirectX FIFO's publication, backpressure and frame pacing with the OpenGL bindings. */
    constructor(ring: RenderRing, private readonly replyArea: (minimum: number) => SharedArrayBuffer) {
        super(ring);
        this.values = new DataView(ring.bytes.buffer, ring.bytes.byteOffset, ring.bytes.byteLength);
    }

    /** Takes ownership of the argument bytes before Java can reuse its arrays or upload buffers. */
    call(code: number, id: number, args: ArrayLike<unknown>, sync = false): unknown {
        let blocks: (Block | undefined)[] | undefined;
        let bytes = 0, output = 0;
        for (let i = 0; i < args.length; i++) {
            const value = args[i];
            if (typeof value !== 'string' && (typeof value !== 'object' || value === null || value instanceof GlStorageRef)) {
                continue;
            }
            // OpenGL consumes only the requested span of a JOGL buffer or a jaggl native index allocation.
            let span: number | undefined;
            if (value instanceof Buffer) {
                const name = glOps[code - FIRST_GL]?.name;
                if (name === 'glDrawElements') {
                    span = Number(args[1]) * vertexComponentBytes(Number(args[2]));
                } else if (name === 'glBufferDataARB') {
                    span = Number(args[1]);
                } else if (name === 'glBufferSubDataARB') {
                    span = Number(args[2]);
                }
            }
            const block = blockFor(value, span);
            (blocks ??= [])[i] = block;
            bytes += align(block.data.byteLength);
            if (block.type !== Tag.String) {
                output += align(block.data.byteLength);
            }
        }
        const ring = this.ring;
        const reply = sync ? this.replyArea(REPLY_HEADER + output + 1024) : undefined;
        if (sync) {
            Atomics.store(ring.control, Control.ReplyDone, 0);
        }
        if (code === GlControl.Present) {
            this.waitFrame();
        }
        const chunks = bytes > ring.inlineLimit;
        if (chunks) {
            const ranges = blocks!.filter((b): b is Block => b !== undefined);
            if (ranges.length === 1) {
                this.sendChunks(ranges[0].data);
            } else {
                const joined = new Uint8Array(bytes);
                let offset = 0;
                for (const { data } of ranges) {
                    joined.set(data, offset);
                    offset += align(data.length);
                }
                this.sendChunks(joined);
            }
        }
        const header = 4 + args.length * 4;
        const length = header + (chunks ? 0 : bytes / 4);
        const at = this.begin(code, length), words = ring.words;
        words[at + 2] = id;
        words[at + 3] = args.length;
        let pos = (at + header) * 4;
        for (let i = 0; i < args.length; i++) {
            const slot = at + 4 + i * 4, value = args[i];
            switch (typeof value) {
                case 'number':
                    words[slot] = Tag.Number;
                    this.values.setFloat64((slot + 1) * 4, value, true);
                    break;
                case 'bigint':
                    words[slot] = Tag.Long;
                    this.values.setBigInt64((slot + 1) * 4, value, true);
                    break;
                case 'boolean':
                    words[slot] = Tag.Boolean;
                    words[slot + 1] = Number(value);
                    break;
                case 'undefined':
                    words[slot] = Tag.Void;
                    break;
                default:
                    if (value === null) {
                        words[slot] = Tag.Null;
                        break;
                    }
                    if (value instanceof GlStorageRef) {
                        words[slot] = Tag.Storage;
                        words[slot + 1] = value.id;
                        words[slot + 2] = value.capacity;
                        words[slot + 3] = value.position;
                        break;
                    }
                    const block = blocks![i]!;
                    words[slot] = block.type;
                    words[slot + 1] = block.data.length;
                    words[slot + 2] = block.limit ?? 0;
                    words[slot + 3] = block.flags ?? 0;
                    if (!chunks) {
                        ring.bytes.set(block.data, pos);
                    }
                    pos += align(block.data.length);
            }
        }
        this.finish(length);
        if (code === GlControl.Present) {
            this.endFrame();
        }
        if (!reply) {
            return;
        }
        this.flush();
        ring.waitFor(() => Atomics.load(ring.control, Control.ReplyDone) !== 0);
        const view = new DataView(reply);
        const tag: Tag = view.getInt32(0, true);
        pos = REPLY_HEADER;
        if (blocks) {
            for (const block of blocks) {
                if (!block || block.type === Tag.String) {
                    continue;
                }
                block.data.set(new Uint8Array(reply, pos, block.data.length));
                pos += align(block.data.length);
            }
        }
        switch (tag) {
            case Tag.Number:
                return view.getFloat64(8, true);
            case Tag.Boolean:
                return view.getInt32(4, true) !== 0;
            case Tag.Long:
                return view.getBigInt64(8, true);
            case Tag.String:
                return readString(new Uint8Array(reply, pos, view.getInt32(4, true)));
            case Tag.Null:
                return null;
            case Tag.Error: {
                const message = readString(new Uint8Array(reply, pos, view.getInt32(4, true)));
                switch (view.getInt32(8, true)) {
                    case ErrorKind.Range:
                        throw new RangeError(message);
                    case ErrorKind.Type:
                        throw new TypeError(message);
                    case ErrorKind.Gl:
                        throw new GLException(message);
                    default:
                        throw new Error(message);
                }
            }
        }
    }
}

export class GlCommandReader {
    private readonly values: DataView;
    private readonly argsByCount: unknown[][] = [];
    private args: unknown[] = [];
    private holdsStorage = false;
    private chunks: Uint8Array | null = null;

    /** Decodes a worker's GL command stream using its own persistent vertex storage. */
    constructor(private readonly ring: RenderRing, public reply: SharedArrayBuffer) {
        this.values = new DataView(ring.bytes.buffer, ring.bytes.byteOffset, ring.bytes.byteLength);
    }

    /** Joins consecutive chunks until the matching GL command is available. */
    chunk(at: number): void {
        this.chunks = this.ring.readChunk(at, this.chunks);
    }

    /** Returns a reusable argument vector. GL commands that keep input bytes own their decoded storage. */
    arguments(at: number, storage: (id: number, cap: number, pos: number) => ByteBuffer): unknown[] {
        const words = this.ring.words, count = words[at + 3];
        if (count !== this.args.length) {
            // Dropping the arguments releases uploaded images and destroyed vertex buffers even
            // if later frames never issue another call of this arity.
            if (this.holdsStorage) this.args.fill(undefined);
            this.args = this.argsByCount[count] ??= new Array<unknown>(count);
        }
        this.holdsStorage = false;
        const args = this.args;
        const source = this.chunks ?? this.ring.bytes;
        let offset = this.chunks ? 0 : (at + 4 + args.length * 4) * 4;
        for (let i = 0; i < args.length; i++) {
            const slot = at + 4 + i * 4, type: Tag = words[slot], n = words[slot + 1];
            switch (type) {
                case Tag.Void:
                    args[i] = undefined;
                    break;
                case Tag.Null:
                    args[i] = null;
                    break;
                case Tag.Number:
                    args[i] = this.values.getFloat64((slot + 1) * 4, true);
                    break;
                case Tag.Long:
                    args[i] = this.values.getBigInt64((slot + 1) * 4, true);
                    break;
                case Tag.Boolean:
                    args[i] = n !== 0;
                    break;
                case Tag.Storage:
                    this.holdsStorage = true;
                    args[i] = storage(n, words[slot + 2], words[slot + 3]);
                    break;
                default: {
                    this.holdsStorage = true;
                    // UpdateStorage copies into the worker's vertex buffer before the FIFO releases this record.
                    const borrow = this.chunks !== null || words[at] === GlControl.UpdateStorage;
                    const data = borrow ? source.subarray(offset, offset + n) : source.slice(offset, offset + n);
                    args[i] = unpack(type, data, words[slot + 2], words[slot + 3]);
                    offset += align(n);
                }
            }
        }
        this.chunks = null;
        return args;
    }

    /** Publishes the exact scalar result and each modified Java output array in argument order. */
    complete(at: number, result: unknown, failed = false): void {
        const view = new DataView(this.reply);
        let offset = REPLY_HEADER;
        // JNI array stores preceding a bounds failure are visible to the caller.
        for (let i = 0; i < this.args.length; i++) {
            const tag = this.ring.words[at + 4 + i * 4];
            if (tag < Tag.I8 || tag > Tag.NioFloats) {
                continue;
            }
            const { data } = blockFor(this.args[i]);
            new Uint8Array(this.reply, offset, data.length).set(data);
            offset += align(data.length);
        }
        if (failed || typeof result === 'string') {
            const data = stringBytes(result instanceof Error ? result.message : String(result));
            const bytes = failed ? data.subarray(0, (view.byteLength - offset) & ~1) : data;
            new Uint8Array(this.reply, offset, bytes.length).set(bytes);
            view.setInt32(0, failed ? Tag.Error : Tag.String, true);
            view.setInt32(4, bytes.length, true);
            if (failed) {
                view.setInt32(8, result instanceof GLException ? ErrorKind.Gl : result instanceof RangeError ? ErrorKind.Range :
                    result instanceof TypeError ? ErrorKind.Type : ErrorKind.Other, true);
            }
        } else {
            const tag = result === null ? Tag.Null : typeof result === 'number' ? Tag.Number :
                typeof result === 'bigint' ? Tag.Long : typeof result === 'boolean' ? Tag.Boolean : Tag.Void;
            view.setInt32(0, tag, true);
            if (typeof result === 'number') {
                view.setFloat64(8, result, true);
            } else if (typeof result === 'bigint') {
                view.setBigInt64(8, result, true);
            } else if (typeof result === 'boolean') {
                view.setInt32(4, Number(result), true);
            }
        }
        Atomics.store(this.ring.control, Control.ReplyDone, 1);
    }
}

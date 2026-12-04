import { CommandWriter } from '../worker/ring';
import { DeviceBinding, FORGET_HANDLE, type RenderOp } from './render-abi';
export { Control, RenderRing } from '../worker/ring';

const CALL_HEADER = 4;

export class RenderWriter extends CommandWriter {
    private device: bigint | undefined;
    private readonly bound = new Array<bigint | undefined>(DeviceBinding.PixelShader + 1);
    private readonly offsets = new Int32Array(DeviceBinding.Indices);
    private readonly strides = new Int32Array(DeviceBinding.Indices);

    /** Removes a page-to-worker COM alias after the native that dropped its last reference. */
    forget(handle: number): void {
        this.device = undefined;
        const at = this.begin(FORGET_HANDLE, 3);
        this.ring.words[at + 2] = handle;
        this.finish(3);
    }

    /** Snapshots a jagdx JNI argument list, including native memory, before control returns to Java. */
    send(op: RenderOp, result: number, args: ArrayLike<any>, payload?: Uint8Array, downloadBytes = 0): void {
        if (op.binding !== undefined && result === 0 && payload === undefined && downloadBytes === 0) {
            this.bind(op, op.binding, args);
            return;
        }
        // Reset replaces device state. Creating or remapping a COM alias can change the object a handle names.
        if (result !== 0 || op.name === 'Reset' || op.binding !== undefined) {
            this.device = undefined;
        }
        if (op.name === 'SetFVF') {
            this.bound[DeviceBinding.Declaration] = undefined;
        }
        this.writeCall(op, result, args, payload, downloadBytes);
    }

    /** Rebinding the same geometry or shader has no effect on a device. Buffer uploads and draws still use the FIFO. */
    private bind(op: RenderOp, binding: DeviceBinding, args: ArrayLike<any>): void {
        const stream = binding === DeviceBinding.FirstStream;
        const slot: number = stream ? args[2] | 0 : binding;
        if (stream && (slot < 0 || slot >= this.offsets.length)) {
            this.writeCall(op, 0, args);
            return;
        }
        const device: bigint = args[1];
        if (device !== this.device) {
            this.bound.fill(undefined);
            this.device = device;
        }
        const handle: bigint = args[stream ? 3 : 2];
        if (this.bound[slot] === handle && (!stream || (this.offsets[slot] === args[4] && this.strides[slot] === args[5]))) {
            return;
        }

        this.writeCall(op, 0, args);
        this.bound[slot] = handle;
        if (stream) {
            this.offsets[slot] = args[4];
            this.strides[slot] = args[5];
        }
    }

    /** Encodes the jagdx native's scalar slots and snapshots its payload before publishing the record. */
    private writeCall(op: RenderOp, result: number, args: ArrayLike<any>, payload?: Uint8Array, downloadBytes = 0): void {
        const ring = this.ring;
        const size = payload?.length ?? downloadBytes;
        const chunks = payload !== undefined && size > ring.inlineLimit;
        if (chunks) {
            this.sendChunks(payload);
        }
        const header = CALL_HEADER + op.fields.length;
        const words = header + (payload && !chunks ? Math.ceil(size / 4) : 0);
        const at = this.begin(op.code, words);
        ring.words[at + 2] = result;
        ring.words[at + 3] = size;
        const start = at + CALL_HEADER;
        const integers = op.wordFields, floats = op.floatFields;
        for (let i = 0; i < integers.length; i++) {
            const field = integers[i];
            ring.words[start + field] = Number(args[field + 1]);
        }
        for (let i = 0; i < floats.length; i++) {
            const field = floats[i];
            ring.floats[start + field] = args[field + 1];
        }
        if (payload && !chunks) {
            ring.bytes.set(payload, (at + header) * 4);
        }
        this.finish(words);
    }

    /** IDirect3DSwapChain9::Present allows the client to work ahead by at most two frames. */
    present(op: RenderOp, args: ArrayLike<any>): void {
        this.waitFrame();
        this.send(op, 0, args);
        this.endFrame();
    }
}

// jaclib.memory.NativeBuffer: copies between Java byte arrays and native memory by address.

import type { ScriptClass } from '../../../jvm/jni';
import * as memory from '../../memory';

export const NativeBuffer: ScriptClass = {
    natives: {
        'put(J[BIII)V': (_self: object, address: bigint, src: Int8Array, srcOffset: number, dstOffset: number, length: number) => {
            memory.write(address, dstOffset, src, srcOffset, length);
        },
        'get(J[BIII)V': (_self: object, address: bigint, dst: Int8Array, dstOffset: number, srcOffset: number, length: number) => {
            memory.read(address, srcOffset, dst, dstOffset, length);
        },
    },
};

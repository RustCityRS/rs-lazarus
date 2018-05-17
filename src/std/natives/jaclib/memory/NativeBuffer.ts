// Copied by rs-lazarus from its std/src/natives/jaclib/memory/NativeBuffer.ts into the RuneScape 3
// (rev 894) client (built 2018-05-17), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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

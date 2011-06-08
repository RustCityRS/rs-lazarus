// Copied by rs-lazarus from its std/src/natives/jaclib/memory/Stream.ts into the RuneScape 2 (rev
// 652) client (built 2011-06-08), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jaclib.memory.Stream: the byte-order helpers behind the client's native vertex streams.

import type { ScriptClass } from '../../../jvm/jni';

const scratchFloat = new Float32Array(1);
const scratchInt = new Int32Array(scratchFloat.buffer);
const littleEndian = new Uint8Array(new Uint32Array([0x01020304]).buffer)[0] === 0x04;

export const Stream: ScriptClass = {
    natives: {
        'floatToRawIntBits(F)I': (_cls: unknown, value: number) => {
            scratchFloat[0] = value;
            return scratchInt[0];
        },
        // The byte of `value` at its lowest address: how the client learns the machine's byte order.
        'getLSB(I)B': (_cls: unknown, value: number) => ((littleEndian ? value : value >>> 24) << 24) >> 24,
    },
};

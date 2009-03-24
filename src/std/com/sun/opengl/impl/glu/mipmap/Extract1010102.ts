// Copied by rs-lazarus from its std/src/com/sun/opengl/impl/glu/mipmap/Extract1010102.ts into the
// RuneScape 2 (rev 540) client (built 2009-03-24), decompiled to TypeScript on 2026-12-25. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type ByteBuffer from '../../../../../../java/nio/ByteBuffer';
import { JavaError, arrayAtF32, arrayPutF32, doubleToInt, requireNonNull } from '../../../../../../jvm';
import type Extract from './Extract';
import Mipmap from './Mipmap';

// com.sun.opengl.impl.mipmap.Extract1010102: the Extract for GL_UNSIGNED_INT_10_10_10_2 (RGBA in bits 31-22, 21-12, 11-2, 1-0).
// extract reads an int at the buffer's position in its byte order (advancing it), swapped when isSwap, into a Java
// long (sign-extended: the bigint below); shove packs into a long and writes its low int at `index` of an IntBuffer
// view made at the buffer's current position.
export default class Extract1010102 implements Extract {
    // com.sun.opengl.impl.mipmap.Extract1010102.$assertionsDisabled:Z
    // <clinit> sets it to !desiredAssertionStatus() (through the synthetic class$(String) and the
    // class$com$sun$opengl$impl$mipmap$Extract1010102 cache); true on the client JVM (no -ea).
    static readonly $assertionsDisabled: boolean = true;

    // com.sun.opengl.impl.mipmap.Extract1010102.<init>()V
    constructor() {
    }

    // com.sun.opengl.impl.mipmap.Extract1010102.extract(ZLjava/nio/ByteBuffer;[F)V
    extract(isSwap: boolean, packedPixel: ByteBuffer | null, extractComponents: Float32Array | null): void {
        const f = Math.fround;
        let uint: bigint;
        if (isSwap) {
            uint = BigInt(-1 & Mipmap.GLU_SWAP_4_BYTES(requireNonNull(packedPixel).getInt()));
        } else {
            uint = BigInt(-1 & requireNonNull(packedPixel).getInt());
        }
        arrayPutF32(extractComponents, 0, f(f(Number((uint & -4194304n) >> 22n)) / 1023));
        arrayPutF32(extractComponents, 1, f(f(Number((uint & 4190208n) >> 12n)) / 1023));
        arrayPutF32(extractComponents, 2, f(f(Number((uint & 4092n) >> 2n)) / 1023));
        arrayPutF32(extractComponents, 3, f(f(Number(uint & 3n)) / 3));
    }

    // com.sun.opengl.impl.mipmap.Extract1010102.shove([FILjava/nio/ByteBuffer;)V
    shove(shoveComponents: Float32Array | null, index: number, packedPixel: ByteBuffer | null): void {
        const f = Math.fround;
        if (!Extract1010102.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 0) && arrayAtF32(shoveComponents, 0) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1010102.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 1) && arrayAtF32(shoveComponents, 1) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1010102.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 2) && arrayAtF32(shoveComponents, 2) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1010102.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 3) && arrayAtF32(shoveComponents, 3) <= 1)) {
            throw new JavaError('AssertionError');
        }

        let uint = BigInt((doubleToInt(f(f(arrayAtF32(shoveComponents, 0) * 1023) + 0.5)) << 22) & -4194304);
        uint |= BigInt((doubleToInt(f(f(arrayAtF32(shoveComponents, 1) * 1023) + 0.5)) << 12) & 0x003ff000);
        uint |= BigInt((doubleToInt(f(f(arrayAtF32(shoveComponents, 2) * 1023) + 0.5)) << 2) & 0x0ffc);
        uint |= BigInt(doubleToInt(f(f(arrayAtF32(shoveComponents, 3) * 3) + 0.5)) & 0x0003);
        requireNonNull(packedPixel)
            .asIntBuffer()
            .put(index, Number(BigInt.asIntN(32, uint)));
    }
}

export { Extract1010102 };

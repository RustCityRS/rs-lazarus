// Copied by rs-lazarus from its std/src/com/sun/opengl/impl/glu/mipmap/Extract1555rev.ts into the
// RuneScape 2 (rev 517) client (built 2008-10-20), decompiled to TypeScript on 2026-12-25. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type ByteBuffer from '../../../../../../java/nio/ByteBuffer';
import { JavaError, arrayAtF32, arrayPutF32, doubleToInt, requireNonNull } from '../../../../../../jvm';
import type Extract from './Extract';
import Mipmap from './Mipmap';

// com.sun.opengl.impl.mipmap.Extract1555rev: the Extract for GL_UNSIGNED_SHORT_1_5_5_5_REV (RGBA in bits 4-0, 9-5, 14-10, 15).
// (sic) extract masks G with 0x003e >> 5, and leaves A undivided (0 or 1); shove packs all four
// channels correctly (A is (int)(a + 0.5f) << 15).
// extract reads a short at the buffer's position in its byte order (advancing it), swapped when isSwap; shove writes
// the packed short at `index` of a ShortBuffer view made at the buffer's current position.
export default class Extract1555rev implements Extract {
    // com.sun.opengl.impl.mipmap.Extract1555rev.$assertionsDisabled:Z
    // <clinit> sets it to !desiredAssertionStatus() (through the synthetic class$(String) and the
    // class$com$sun$opengl$impl$mipmap$Extract1555rev cache); true on the client JVM (no -ea).
    static readonly $assertionsDisabled: boolean = true;

    // com.sun.opengl.impl.mipmap.Extract1555rev.<init>()V
    constructor() {
    }

    // com.sun.opengl.impl.mipmap.Extract1555rev.extract(ZLjava/nio/ByteBuffer;[F)V
    extract(isSwap: boolean, packedPixel: ByteBuffer | null, extractComponents: Float32Array | null): void {
        const f = Math.fround;
        let ushort: number;
        if (isSwap) {
            ushort = 0x0000ffff & Mipmap.GLU_SWAP_2_BYTES(requireNonNull(packedPixel).getShort());
        } else {
            ushort = 0x0000ffff & requireNonNull(packedPixel).getShort();
        }
        arrayPutF32(extractComponents, 0, f(f(ushort & 0x001f) / 31));
        arrayPutF32(extractComponents, 1, f(f((ushort & 0x003e) >> 5) / 31));
        arrayPutF32(extractComponents, 2, f(f((ushort & 0x7c00) >> 10) / 31));
        arrayPutF32(extractComponents, 3, f((ushort & 0x8000) >> 15));
    }

    // com.sun.opengl.impl.mipmap.Extract1555rev.shove([FILjava/nio/ByteBuffer;)V
    shove(shoveComponents: Float32Array | null, index: number, packedPixel: ByteBuffer | null): void {
        const f = Math.fround;
        if (!Extract1555rev.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 0) && arrayAtF32(shoveComponents, 0) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1555rev.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 1) && arrayAtF32(shoveComponents, 1) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1555rev.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 2) && arrayAtF32(shoveComponents, 2) <= 1)) {
            throw new JavaError('AssertionError');
        }
        if (!Extract1555rev.$assertionsDisabled && !(0 <= arrayAtF32(shoveComponents, 3) && arrayAtF32(shoveComponents, 3) <= 1)) {
            throw new JavaError('AssertionError');
        }

        let ushort = doubleToInt(f(f(arrayAtF32(shoveComponents, 0) * 31) + 0.5)) & 0x001f;
        ushort |= (doubleToInt(f(f(arrayAtF32(shoveComponents, 1) * 31) + 0.5)) << 5) & 0x03e0;
        ushort |= (doubleToInt(f(f(arrayAtF32(shoveComponents, 2) * 31) + 0.5)) << 10) & 0x7c00;
        ushort |= (doubleToInt(f(arrayAtF32(shoveComponents, 3) + 0.5)) << 15) & 0x8000;
        requireNonNull(packedPixel)
            .asShortBuffer()
            .put(index, (ushort << 16) >> 16);
    }
}

export { Extract1555rev };

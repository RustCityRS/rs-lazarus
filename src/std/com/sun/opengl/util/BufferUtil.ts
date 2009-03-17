// Copied by rs-lazarus from its std/src/com/sun/opengl/util/BufferUtil.ts into the RuneScape 2 (rev
// 536) client (built 2009-03-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import ByteBuffer from '../../../../java/nio/ByteBuffer';
import ByteOrder from '../../../../java/nio/ByteOrder';
import type FloatBuffer from '../../../../java/nio/FloatBuffer';
import type IntBuffer from '../../../../java/nio/IntBuffer';
import type ShortBuffer from '../../../../java/nio/ShortBuffer';

// com.sun.opengl.util.BufferUtil as shipped in the 530 HD jogl.jar (shrunk by ProGuard to the five members below).
// GLU.copyToByteBuffer(Ljava/nio/Buffer;)Ljava/nio/ByteBuffer; is the only caller: it copies a ByteBuffer whose
// position is not 0, or any Short/Int/FloatBuffer, into a new native-order direct ByteBuffer before mipmapping.
// The client passes ByteBuffer.wrap(byte[]) at position 0, so it never gets here; the port is complete anyway.
export default class BufferUtil {
    // com.sun.opengl.util.BufferUtil.<init>() was removed by ProGuard; the class is static-only.
    private constructor() {
    }

    // com.sun.opengl.util.BufferUtil.newByteBuffer(I)Ljava/nio/ByteBuffer;
    static newByteBuffer(numElements: number): ByteBuffer {
        const bb = ByteBuffer.allocateDirect(numElements);
        bb.order(ByteOrder.nativeOrder());
        return bb;
    }

    // com.sun.opengl.util.BufferUtil.copyByteBuffer(Ljava/nio/ByteBuffer;)Ljava/nio/ByteBuffer;
    static copyByteBuffer(orig: ByteBuffer): ByteBuffer {
        const dest = BufferUtil.newByteBuffer(orig.remaining());
        orig.mark();
        dest.put(orig);
        orig.reset();
        dest.rewind();
        return dest;
    }

    // com.sun.opengl.util.BufferUtil.copyFloatBufferAsByteBuffer(Ljava/nio/FloatBuffer;)Ljava/nio/ByteBuffer;
    static copyFloatBufferAsByteBuffer(orig: FloatBuffer): ByteBuffer {
        const dest = BufferUtil.newByteBuffer(Math.imul(orig.remaining(), 4));
        orig.mark();
        dest.asFloatBuffer().put(orig);
        orig.reset();
        dest.rewind();
        return dest;
    }

    // com.sun.opengl.util.BufferUtil.copyIntBufferAsByteBuffer(Ljava/nio/IntBuffer;)Ljava/nio/ByteBuffer;
    static copyIntBufferAsByteBuffer(orig: IntBuffer): ByteBuffer {
        const dest = BufferUtil.newByteBuffer(Math.imul(orig.remaining(), 4));
        orig.mark();
        dest.asIntBuffer().put(orig);
        orig.reset();
        dest.rewind();
        return dest;
    }

    // com.sun.opengl.util.BufferUtil.copyShortBufferAsByteBuffer(Ljava/nio/ShortBuffer;)Ljava/nio/ByteBuffer;
    static copyShortBufferAsByteBuffer(orig: ShortBuffer): ByteBuffer {
        const dest = BufferUtil.newByteBuffer(Math.imul(orig.remaining(), 2));
        orig.mark();
        dest.asShortBuffer().put(orig);
        orig.reset();
        dest.rewind();
        return dest;
    }
}

export { BufferUtil };

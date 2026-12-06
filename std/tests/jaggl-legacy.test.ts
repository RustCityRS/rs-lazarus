import { expect, test } from 'bun:test';
import { JniMethod, registerJniClass, registerScriptLibrary } from '../src/jvm/jni';
import { System } from '../src/java/lang/System';
import * as memory from '../src/natives/memory';
import { LegacyContext, LegacyOpenGL, LegacyX11Dri } from '../src/natives/jaggl/legacy';
import { JagglNativeHeap, JagglNativeStream } from '../src/natives/jaggl/memory';

class FakeLegacyHeap {
    peer = 0n;
}

class FakeLegacyGl {
    nativeid = 0n;
}

class FakeLegacyContext {
    nativeid = 0n;
}

registerJniClass(FakeLegacyHeap, 'jaggl/memory/NativeHeap', { fields: { 'peer:J': 'peer' } });
registerJniClass(FakeLegacyGl, 'jaggl/opengl', { fields: { 'nativeid:J': 'nativeid' } });
registerJniClass(FakeLegacyContext, 'jaggl/context', { fields: { 'nativeid:J': 'nativeid' } });

registerScriptLibrary('jaggl', {
    'jaggl/context': LegacyContext,
    'jaggl/opengl': LegacyOpenGL,
    'jaggl/X11/dri': LegacyX11Dri,
    'jaggl/memory/NativeHeap': JagglNativeHeap,
    'jaggl/memory/NativeStream': JagglNativeStream,
});
System.load('jaggl.dll');

test('jaggl/memory/NativeHeap and NativeStream (581-604) round-trip native memory at offsets', () => {
    const allocHeap = new JniMethod('jaggl/memory/NativeHeap', 'allocateHeap', '(I)V');
    const deallocHeap = new JniMethod('jaggl/memory/NativeHeap', 'deallocateHeap', '()V');
    const allocBuf = new JniMethod('jaggl/memory/NativeHeap', 'allocateBuffer', '(I)I');
    const deallocBuf = new JniMethod('jaggl/memory/NativeHeap', 'deallocateBuffer', '(I)V');
    const getAddr = new JniMethod('jaggl/memory/NativeHeap', 'getBufferAddress', '(I)J');
    const put = new JniMethod('jaggl/memory/NativeHeap', 'put', '(I[BII)V');
    const get = new JniMethod('jaggl/memory/NativeHeap', 'get', '(I[BII)V');
    const floatBits = new JniMethod('jaggl/memory/NativeStream', 'floatToRawIntBits', '(F)I');
    const getLSB = new JniMethod('jaggl/memory/NativeStream', 'getLSB', '(I)B');

    const heap = new FakeLegacyHeap();
    allocHeap.call(heap, 4096);
    expect(heap.peer).not.toBe(0n);

    const handle = allocBuf.call(heap, 64) as number;
    expect(handle).toBeGreaterThan(0);

    const src = new Int8Array([10, 20, 30, -40, 50]);
    put.call(heap, handle, src, 8, 5);

    const addr = getAddr.call(heap, handle) as bigint;
    expect(addr).not.toBe(0n);
    expect(Array.from(memory.view(addr + 8n, 5))).toEqual([10, 20, 30, 216, 50]);

    const dst = new Int8Array(5);
    get.call(heap, handle, dst, 8, 5);
    expect(Array.from(dst)).toEqual([10, 20, 30, -40, 50]);

    expect(floatBits.call(null, 1.5)).toBe(0x3fc00000);
    // Little-endian host: -65536 (0xffff0000) has low byte 0, so big-endian check (-1) is false.
    expect(getLSB.call(null, -65536)).toBe(0);

    deallocBuf.call(heap, handle);
    deallocHeap.call(heap);
    expect(heap.peer).toBe(0n);
});

test('jaggl/context and jaggl/X11/dri (555-578) manage peers and report capabilities', () => {
    const init = new JniMethod('jaggl/context', 'init', '(Ljaggl/opengl;)V');
    const choose1 = new JniMethod('jaggl/context', 'choosePixelFormat1', '(Ljava/awt/Component;II)Z');
    const getAlphaBits = new JniMethod('jaggl/context', 'getAlphaBits', '()I');
    const getExtensions = new JniMethod('jaggl/context', 'getExtensionsString', '()Ljava/lang/String;');
    const getLastError = new JniMethod('jaggl/context', 'getLastError', '()I');
    const destroy = new JniMethod('jaggl/context', 'destroy', '()Z');
    const driOpen = new JniMethod('jaggl/X11/dri', 'open', '(Ljava/lang/String;)Z');
    const driClose = new JniMethod('jaggl/X11/dri', 'close', '()Z');

    const ctx = new FakeLegacyContext();
    const gl = new FakeLegacyGl();
    init.call(ctx, gl);
    expect(ctx.nativeid).not.toBe(0n);
    expect(gl.nativeid).toBe(ctx.nativeid);

    expect(choose1.call(ctx, {}, 4, 8)).toBe(true);
    expect(getAlphaBits.call(ctx)).toBe(8);
    expect(getExtensions.call(ctx)).toContain('WGL_ARB_multisample');
    expect(getLastError.call(ctx)).toBe(0);
    expect(destroy.call(ctx)).toBe(true);
    expect(ctx.nativeid).toBe(0n);
    expect(gl.nativeid).toBe(0n);

    expect(driOpen.call(null, 'libGL.so.1')).toBe(false);
    expect(driClose.call(null)).toBe(true);
});

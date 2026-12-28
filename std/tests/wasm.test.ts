import { expect, test } from 'bun:test';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { allocate, blockAt, free } from '../src/natives/memory';

test('native memory is zeroed after freeing and reusing the top of the heap', () => {
    const old = allocate(65536);
    blockAt(old)!.fill(0x55);
    free(old);
    const first = allocate(32768);
    const second = allocate(65536);
    try {
        expect(blockAt(first)!.every(x => x === 0)).toBe(true);
        expect(blockAt(second)!.every(x => x === 0)).toBe(true);
    } finally {
        free(second);
        free(first);
    }
});

// Run through the same front end, bundled compiler, optimizer, glue and mirrors as a client.
// Use synchronous script natives so the test does not need a WebGPU device or a JSPI host.
test('optimized WasmGC client preserves Java exceptions, NIO copies and legacy jaggl arguments', () => {
    const root = join(import.meta.dir, '..');
    const project = mkdtempSync(join(tmpdir(), 'lazarus-wasm-test-'));
    const src = join(project, 'src');
    const run = (...args: string[]) => {
        const result = Bun.spawnSync([process.execPath, ...args], { cwd: project });
        if (result.exitCode !== 0) throw new Error(result.stderr.toString() + result.stdout.toString());
        return result.stdout.toString();
    };
    const tool = (name: string) => join(root, 'tools/wasm', name + '.ts');
    try {
        mkdirSync(src);
        cpSync(join(root, 'src'), join(src, 'std'), { recursive: true });
        cpSync(join(root, 'tsconfig.json'), join(project, 'tsconfig.json'));
        writeFileSync(join(src, 'index.ts'), "export { Probe } from './Probe';");
        writeFileSync(join(src, 'Probe.ts'), probe);
        writeFileSync(join(src, 'boot.ts'), boot);
        writeFileSync(join(project, 'run.ts'), runner);
        run(tool('frontend'), project, 'ir.json');
        run(tool('backend'), 'ir.json', '-o', 'probe.wasm');
        run(tool('optimize'), 'probe.wasm');
        run(tool('glue'), project, 'ir.json', 'probe.wasm.json');
        expect(JSON.parse(run('run.ts'))).toEqual({
            contentArea: 760 * 500,
            innerBreak: 0,
            throwingCleanup: 1,
            catchReturn: 8,
            nonNull: 17,
            overlap: 4,
            retainedArrays: 42,
            heapView: 5678,
            directView: 5678,
            readOnlyPosition: 0,
            nullRange: 1,
            charIsShort: false,
            heapGL: 123,
            directGL: 456,
            nativeRanges: [[4, 0, 3, 0, 0, 9], [3, 2, 0], [3, 7, 42], [3, 6, 42]],
            heapReadback: [84, 11],
            matrices: [[1, 1], [2, 2], [3, 3]],
            reads: [42, -42, -42, -42],
            nullCheck: 'NullPointerException',
            arrayCopy: 'ArrayStoreException',
        });
    } finally {
        rmSync(project, { recursive: true, force: true });
    }
}, 60000);

const runner = `
// This client never suspends. Bun can load its synchronous imports without JSPI.
WebAssembly.Suspending ??= function (fn) { return fn; };
WebAssembly.promising ??= (fn) => fn;
globalThis.fetch = async () => new Response(Bun.file('probe.wasm'));
setTimeout(() => process.exit(1), 5000);
await import('./src/wasm-boot');
`;

const boot = `
import { Probe } from '.';
import { jniLoadFile, registerScriptLibrary } from './std/jvm/jni';
const ranges = [];
const matrices = [];
registerScriptLibrary('jaggl', {
    'jaggl/OpenGL': { natives: {
        'glLoadMatrixf([FI)V': (_, data, off) => {
            const value = data[off];
            if (value === 2) globalThis.lazarusWasm.memory.grow(1);
            matrices.push([value, data[off]]);
        },
        'glProgramLocalParameter4fvARB(II[FI)V': (_, target, index, data, off) => {
            ranges.push([data.length, off, ...data.subarray(off, off + 4)]);
        },
    } },
    'jaggl/memory/NativeHeap': { natives: {
        'put(I[BII)V': (_, handle, data, off, len) => ranges.push([data.length, off, data[0]]),
        'get(I[BII)V': (_, handle, data, off, len) => {
            ranges.push([data.length, off, data[0]]);
            data[0] = 84;
        },
    } },
    'jaggl/opengl': { natives: {
        'glGetIntegerv1(ILjava/lang/Object;I)V': (_, name, data, off) => { data[off >>> 2] = 123; },
        'glGetFloatv0(ILjava/lang/Object;I)V': (_, name, data, off) => { data.putInt(off, 456); },
    } },
});
jniLoadFile('jaggl.dll');
const readback = Probe.nativeRanges();
Probe.matrices();
const e = new Error('test');
const results = {
    contentArea: Probe.contentArea(),
    innerBreak: Probe.label(),
    throwingCleanup: Probe.cleanup(e),
    catchReturn: Probe.testCatch(e),
    nonNull: Probe.require({}),
    overlap: Probe.copy(),
    retainedArrays: Probe.retainedArrays(),
    heapView: Probe.aliased(false),
    directView: Probe.aliased(true),
    readOnlyPosition: Probe.readOnly(),
    nullRange: Probe.nullRange(),
    charIsShort: Probe.types(),
    heapGL: Probe.query(),
    directGL: Probe.queryDirect(),
    nativeRanges: ranges,
    heapReadback: [readback[0], readback[3]],
    matrices,
    reads: [Probe.read(1, 1), Probe.read(2, 1), Probe.read(-1, 1), Probe.read(0, -1)],
};
try { Probe.require(null); } catch (err) { results.nullCheck = err.constructor.name; }
try { Probe.mixed(); } catch (err) { results.arrayCopy = err.constructor.name; }
console.log(JSON.stringify(results));
process.exit(0);
`;

const probe = `
import { type int, requireNonNull } from './std/jvm';
import { JniMethod } from './std/jvm/jni';
import { Container } from './std/java/awt/Container';
import { ByteArrayInputStream } from './std/java/io/ByteArrayInputStream';
import { System } from './std/java/lang/System';
import { ByteBuffer } from './std/java/nio/ByteBuffer';
import { ByteOrder } from './std/java/nio/ByteOrder';
import { IntBuffer } from './std/java/nio/IntBuffer';
import { FloatBuffer } from './std/java/nio/FloatBuffer';
import { ReadOnlyBufferException } from './std/java/nio/ReadOnlyBufferException';
import { HashMap } from './std/java/util/HashMap';
import { AtomicReference } from './std/java/util/concurrent/atomic/AtomicReference';

const get = new JniMethod('jaggl/opengl', 'glGetIntegerv1', '(ILjava/lang/Object;I)V');
const direct = new JniMethod('jaggl/opengl', 'glGetFloatv0', '(ILjava/lang/Object;I)V');
const programLocal = new JniMethod('jaggl/OpenGL', 'glProgramLocalParameter4fvARB', '(II[FI)V');
const heapPut = new JniMethod('jaggl/memory/NativeHeap', 'put', '(I[BII)V');
const heapGet = new JniMethod('jaggl/memory/NativeHeap', 'get', '(I[BII)V');
const loadMatrix = new JniMethod('jaggl/OpenGL', 'glLoadMatrixf', '([FI)V');

export class Probe {
    static count: int = 0;

    static contentArea(): int {
        const container = new Container();
        container.setSize(765, 503);
        const insets = container.getInsets();
        insets.left = 2;
        insets.right = 3;
        insets.top = 1;
        insets.bottom = 2;
        const width = container.getSize().width - insets.left - insets.right;
        const height = container.getSize().height - insets.top - insets.bottom;
        return (width * height) | 0;
    }

    static retainedArrays(): int {
        const key = new Int32Array(1);
        const values = new Array<Int32Array | null>(1).fill(null);
        const map = new HashMap<Int32Array, Array<Int32Array | null>>();
        map.put(key, values);
        const ref = new AtomicReference<Int32Array>(key);
        values[0] = ref.get();
        const saved = new AtomicReference<Array<Int32Array | null>>();
        saved.set(map.get(key));
        const stored: Array<Int32Array | null> | null = saved.get();
        const item: Int32Array | null = stored![0];
        item![0] = 42;
        return key[0];
    }

    static require(x: unknown): int {
        requireNonNull(x);
        return 17;
    }

    static handle(x: unknown): int {
        try {
            throw x;
        } catch {
            return 7;
        } finally {
            Probe.count++;
        }
    }

    static testCatch(x: unknown): int {
        Probe.count = 0;
        const result: int = Probe.handle(x);
        return (result + Probe.count) | 0;
    }

    static label(): int {
        Probe.count = 0;
        try {
            inner: { break inner; }
            return Probe.count;
        } finally {
            Probe.count++;
        }
    }

    static cleanup(x: unknown): int {
        Probe.count = 0;
        try {
            try {
                return 0;
            } finally {
                Probe.count++;
                throw x;
            }
        } catch {
            return Probe.count;
        }
    }

    static nullRange(): int {
        const b = FloatBuffer.allocate(1).asReadOnlyBuffer();
        try {
            b.put(null, -1, 1);
        } catch (err) {
            return err instanceof ReadOnlyBufferException ? 1 : 0;
        }
        return -1;
    }

    static copy(): int {
        const a = new Int32Array([1, 2, 3, 4, 5]);
        const ints = IntBuffer.wrap(a);
        ints.position(1);
        ints.put(a, 0, 4);
        return a[4];
    }

    static aliased(direct: boolean): int {
        const b = direct ? ByteBuffer.allocateDirect(16) : ByteBuffer.allocate(16);
        const src = b.asIntBuffer();
        src.put(0, 1234);
        src.put(1, 5678);
        src.limit(2);
        b.order(ByteOrder.LITTLE_ENDIAN);
        const dst = b.asIntBuffer();
        dst.position(1);
        dst.put(src);
        return dst.get(2) | 0;
    }

    static readOnly(): int {
        const b = FloatBuffer.allocate(1).asReadOnlyBuffer();
        try {
            b.put(1);
        } catch {
            return b.position() | 0;
        }
        return -1;
    }

    static types(): boolean {
        const x: unknown = new Uint16Array(1);
        return x instanceof Int16Array;
    }

    static mixed(): int {
        const x = new Uint16Array([65535]);
        const y = new Int16Array(1);
        System.arraycopy(x, 0, y, 0, 1);
        return y[0];
    }

    static read(off: int, len: int): int {
        const src = new ByteArrayInputStream(new Int8Array([42, 43]));
        const a = new Int8Array(2);
        try {
            src.read(a, off, len);
        } catch {
            return -(src.read() | 0);
        }
        return a[1];
    }

    static query(): int {
        const a: unknown = new Int32Array(2);
        get.call(Probe, 1, a, 4);
        return (a as Int32Array)[1];
    }

    static queryDirect(): int {
        const b = ByteBuffer.allocateDirect(8);
        direct.call(Probe, 1, b, 4);
        return b.getInt(4) | 0;
    }

    static matrices(): void {
        const matrix = new Float32Array(16);
        for (let i = 1; i <= 3; i++) {
            matrix[0] = i;
            loadMatrix.call(Probe, matrix, 0);
        }
    }

    static nativeRanges(): Int8Array {
        const params = new Float32Array(32768);
        params[100] = 3;
        params[103] = 9;
        programLocal.call(Probe, 34336, 1, params, 100);
        // Out-of-bounds requests reach the native with the original arguments.
        programLocal.call(Probe, 34336, 1, new Float32Array(3), 2);
        const bytes = new Int8Array(8192);
        bytes[0] = 42;
        bytes[3] = 11;
        heapPut.call(Probe, 0, bytes, 7, 3);
        heapGet.call(Probe, 0, bytes, 6, 3);
        return bytes;
    }
}
`;

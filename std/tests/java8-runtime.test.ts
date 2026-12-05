import { expect, spyOn, test } from 'bun:test';
import { BufferedReader } from '../src/java/io/BufferedReader';
import { ByteArrayInputStream } from '../src/java/io/ByteArrayInputStream';
import { ByteArrayOutputStream } from '../src/java/io/ByteArrayOutputStream';
import { IOException } from '../src/java/io/IOException';
import { StringReader } from '../src/java/io/StringReader';
import { Class } from '../src/java/lang/Class';
import { Float } from '../src/java/lang/Float';
import { Integer } from '../src/java/lang/Integer';
import { NegativeArraySizeException } from '../src/java/lang/NegativeArraySizeException';
import { Array as ReflectArray } from '../src/java/lang/reflect/Array';
import { ClassCastException } from '../src/java/lang/ClassCastException';
import { IllegalArgumentException } from '../src/java/lang/IllegalArgumentException';
import { IndexOutOfBoundsException } from '../src/java/lang/IndexOutOfBoundsException';
import { InterruptedException } from '../src/java/lang/InterruptedException';
import { NullPointerException } from '../src/java/lang/NullPointerException';
import { NumberFormatException } from '../src/java/lang/NumberFormatException';
import { ProcessBuilder } from '../src/java/lang/ProcessBuilder';
import { SoftReference } from '../src/java/lang/ref/SoftReference';
import { Thread } from '../src/java/lang/Thread';
import { Throwable } from '../src/java/lang/Throwable';
import { BigInteger } from '../src/java/math/BigInteger';
import { URL as JavaURL } from '../src/java/net/URL';
import { MalformedURLException } from '../src/java/net/MalformedURLException';
import { MessageDigest } from '../src/java/security/MessageDigest';
import { ECFieldF2m } from '../src/java/security/spec/ECFieldF2m';
import { DecimalFormat } from '../src/java/text/DecimalFormat';
import { ParseException } from '../src/java/text/ParseException';
import { SimpleDateFormat } from '../src/java/text/SimpleDateFormat';
import { ArrayList } from '../src/java/util/ArrayList';
import { BitSet } from '../src/java/util/BitSet';
import { Calendar } from '../src/java/util/Calendar';
import { Date as JavaDate } from '../src/java/util/Date';
import { TimeZone } from '../src/java/util/TimeZone';
import { Collections } from '../src/java/util/Collections';
import { ConcurrentModificationException } from '../src/java/util/ConcurrentModificationException';
import { ArrayBlockingQueue } from '../src/java/util/concurrent/ArrayBlockingQueue';
import { CancellationException } from '../src/java/util/concurrent/CancellationException';
import { ExecutionException } from '../src/java/util/concurrent/ExecutionException';
import { Future } from '../src/java/util/concurrent/Future';
import { FutureTask } from '../src/java/util/concurrent/FutureTask';
import { RejectedExecutionException } from '../src/java/util/concurrent/RejectedExecutionException';
import { ThreadPoolExecutor } from '../src/java/util/concurrent/ThreadPoolExecutor';
import { TimeUnit } from '../src/java/util/concurrent/TimeUnit';
import { HttpsURLConnection } from '../src/javax/net/ssl/HttpsURLConnection';
import { ThrowableOps, checkCast, checkCastInterface, checkCastString } from '../src/jvm';

test('soft reference hits, eviction and trimming preserve access order and weak recovery', () => {
    SoftReference.trimPinned(1);
    const targets = Array.from({ length: 4096 }, () => ({}));
    const refs = targets.map(target => new SoftReference(target));
    const weakRead = spyOn(WeakRef.prototype, 'deref');
    try {
        // Reading the oldest reference protects it. Inserting one more evicts reference 1.
        expect(refs[0].get()).toBe(targets[0]);
        const extra = new SoftReference({});
        expect(weakRead).not.toHaveBeenCalled();
        expect(refs[1].get()).toBe(targets[1]);
        expect(weakRead).toHaveBeenCalledTimes(1);

        // Re-pinning reference 1 evicted reference 2. Simulate collection of unpinned targets.
        weakRead.mockReturnValue(undefined);
        expect(refs[2].get()).toBeNull();
        expect(refs[1].get()).toBe(targets[1]);
        expect(refs[0].get()).toBe(targets[0]);
        extra.clear();
        expect(extra.get()).toBeNull();

        // 4095 entries remain. Drop the oldest 2047, starting with reference 3.
        SoftReference.trimPinned();
        expect(refs[2049].get()).toBeNull();
        expect(refs[2050].get()).toBe(targets[2050]);
        expect(refs[0].get()).toBe(targets[0]);
    } finally {
        weakRead.mockRestore();
        SoftReference.trimPinned(1);
    }
});

test('printStackTrace accepts native errors and calls the Java receiver for Java exceptions', () => {
    const lines: string[] = [];
    const writer = { println: (line: string) => lines.push(line) };
    const native = new TypeError('null array');
    ThrowableOps.printStackTrace(native, writer);
    expect(lines).toEqual([native.stack!]);

    const java = new IllegalArgumentException('bad argument');
    const print = spyOn(java, 'printStackTrace');
    ThrowableOps.printStackTrace(java, writer);
    expect(print).toHaveBeenCalledWith(writer);
    expect(lines[1]).toBe(java.stack!);
    expect(() => ThrowableOps.printStackTrace(null, writer)).toThrow(NullPointerException);
});

// OpenJDK 8 MessageDigest over byte[i] = (byte)(37 * i + 17), across SHA-256 padding and block boundaries.
const digests = new Map([
    [0, 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'],
    [55, '80101b9d1281ccb3b9fb63729c2f80dab4ae7a56b55b954e9cc6451bf2825b52'],
    [56, '0814299f4494565303090505b77ee5863c6672a94e4999fbbff8ec396d58bf55'],
    [63, '4bc2da88441f15a6ed90d3dacd20cc601703a419c7568a7dc7bf59d88c9a21fb'],
    [64, '281202b0dcadec296df6e31b394a7604a0eaad74f1dd7bc127c944ba18c2fc83'],
    [65, 'f0a83190bd50aa46bb2740275e374e918b0ea3d8330fb8679bd88f1af8d761e7'],
    [129, '9d10ceb3d0a8264cf9531f5462b258e898412d1268b89f0d9322bbeab2e1fcd6'],
]);

test('SHA-256 digest consumes the requested range and resets after every result', () => {
    const md = MessageDigest.getInstance('SHA-256');
    const bytes = Int8Array.from({ length: 129 }, (_, i) => 37 * i + 17);
    for (const [length, expected] of digests) {
        if (length) {
            md.update(bytes[0]);
            md.update(bytes, 1, length - 1);
        }
        expect(Buffer.from(md.digest()).toString('hex')).toBe(expected);
    }
    expect(() => md.update(bytes, 100, 30)).toThrow(IllegalArgumentException);
});

test('byte streams copy on export, retain data after close and implement Java EOF and bounds', () => {
    const output = new ByteArrayOutputStream(0);
    output.write(255);
    output.write(Int8Array.of(1, 2, 3), 1, 2);
    const copy = output.toByteArray();
    copy[1] = 77;
    output.close();
    expect([...output.toByteArray()]).toEqual([-1, 2, 3]);
    const input = new ByteArrayInputStream(output.toByteArray(), 1, 2);
    expect(input.read()).toBe(2);
    input.mark(1);
    expect(input.read()).toBe(3);
    expect(input.read(new Int8Array(0))).toBe(-1);
    input.reset();
    expect(input.read()).toBe(3);
    expect(() => input.read(copy, -1, 0)).toThrow(IndexOutOfBoundsException);
    output.reset();
    expect(output.size()).toBe(0);
});

test('byte array skips honor long bounds and the current mark', () => {
    const input = new ByteArrayInputStream(Int8Array.of(0, 7, 8, 9), 1, 2);
    expect(input.skip(-1n)).toBe(0n);
    expect(input.skip(1n)).toBe(1n);
    input.mark(0);
    expect(input.skip(0x7fff_ffff_ffff_ffffn)).toBe(1n);
    expect(input.read()).toBe(-1);
    input.reset();
    expect(input.read()).toBe(8);
});

test('component URL construction preserves explicit ports, IPv6 hosts, query and fragment', () => {
    const url = new JavaURL('HTTP', '::1', 80, '/ms?m=x#part');
    expect(url.toString()).toBe('http://[::1]:80/ms?m=x#part');
    expect(url.getHost()).toBe('[::1]');
    expect(new JavaURL('file', null, -1, '/cache').getHost()).toBeNull();
    expect(() => new JavaURL('http', 'host', -2, '/')).toThrow(MalformedURLException);
    expect(() => new JavaURL('http', 'host/path', 80, '/')).toThrow(MalformedURLException);
});

test('ProcessBuilder snapshots varargs and validates them before requesting a process', () => {
    const command = ['tool'];
    const builder = new ProcessBuilder(command);
    command[0] = 'changed';
    expect(() => builder.start()).toThrow('Cannot run program "tool"');
    expect(() => new ProcessBuilder([]).start()).toThrow(IndexOutOfBoundsException);
    expect(() => new ProcessBuilder([null]).start()).toThrow(NullPointerException);
    expect(() => new ProcessBuilder(['a\0b']).start()).toThrow(IOException);
});

test('readers preserve UTF-16 units, line endings and marked positions', () => {
    const reader = new BufferedReader(new StringReader('a\r\n\ud83d\ude00\nz'));
    expect(reader.readLine()).toBe('a');
    reader.mark(8);
    expect(reader.read()).toBe(0xd83d);
    reader.reset();
    expect(reader.readLine()).toBe('\ud83d\ude00');
    expect(reader.read()).toBe(122);
    expect(reader.readLine()).toBeNull();
});

test('numeric and calendar results match Java 8 rounding, radix and range checks', () => {
    const value = new BigInteger((1n << 64n) + (1n << 40n) + 1n);
    expect(new Uint32Array(Float32Array.of(value.floatValue()).buffer)[0]).toBe(0x5f800001);
    expect(new BigInteger('１２３４５').toString(16)).toBe('3039');
    expect(new BigInteger('21').modPow(new BigInteger('-3'), new BigInteger('101')).value).toBe(13n);
    expect(() => new BigInteger('1z')).toThrow(NumberFormatException);
    const decimal = new DecimalFormat('##0.00');
    expect([2.675, 1.125, -1.375].map(n => decimal.format(n))).toEqual(['2.67', '1.12', '-1.38']);
    const dates = new SimpleDateFormat('yyyyMMddHHmmss.SSSz');
    dates.setLenient(false);
    expect(dates.parse('20000229000102.003GMT+05:30').getTime()).toBe(951762662003n);
    expect(() => dates.parse('20010229000102.003Z')).toThrow(ParseException);
});

test('list views mutate their parent, detect external changes and preserve read-only iterators', () => {
    const list = new ArrayList<number>();
    for (let i = 0; i < 6; i++) {
        list.add(i);
    }
    const view = list.subList(1, 5);
    view.subList(1, 3).clear();
    expect(view.toArray()).toEqual([1, 4]);
    expect(list.toArray()).toEqual([0, 1, 4, 5]);
    const it = view.listIterator();
    expect(it.next()).toBe(1);
    it.add(2);
    expect(list.toArray()).toEqual([0, 1, 2, 4, 5]);
    list.add(6);
    expect(() => view.size()).toThrow(ConcurrentModificationException);
    expect(() => Collections.emptyList().listIterator().add(null)).toThrow();
});

test('BitSet searches across word boundaries and EC reduction polynomials are defensive copies', () => {
    const bits = new BitSet();
    bits.set(30, 66);
    expect(bits.nextSetBit(0)).toBe(30);
    expect(bits.nextClearBit(32)).toBe(66);
    expect(bits.nextSetBit(66)).toBe(-1);
    const terms = Int32Array.of(7, 6, 3);
    const field = new ECFieldF2m(163, terms);
    terms[0] = 0;
    field.getMidTermsOfReductionPolynomial()![1] = 0;
    expect([...field.getMidTermsOfReductionPolynomial()!]).toEqual([7, 6, 3]);
});

test('HTTPS buffers the request, shares one fetch and exposes error bodies', async () => {
    const fetch = globalThis.fetch;
    let count = 0;
    globalThis.fetch = (async (_input, init) => {
        count++;
        expect(init?.method).toBe('POST');
        expect([...new Uint8Array(await new Response(init?.body).arrayBuffer())]).toEqual([1, 255]);
        return new Response('busy', { status: 503, headers: { 'content-length': '4' } });
    }) as typeof fetch;
    try {
        const connection = new JavaURL('https://client.invalid/api').openConnection();
        expect(connection).toBeInstanceOf(HttpsURLConnection);
        const http = connection as HttpsURLConnection;
        http.setDoOutput(true);
        http.getOutputStream().write(Int8Array.of(1, -1));
        expect(await Promise.all([http.getResponseCode(), http.getContentLength()])).toEqual([503, 4]);
        expect(count).toBe(1);
        expect(await http.getErrorStream()!.read()).toBe(98);
        await expect(http.getInputStream()).rejects.toThrow();
    } finally {
        globalThis.fetch = fetch;
    }
});

test('future completion, failure and interruption follow Java executor semantics', async () => {
    const done = new FutureTask({ call: () => 42 });
    expect(done instanceof Future).toBe(true);
    expect(done.run()).toBeUndefined();
    expect(done.isDone()).toBe(true);
    expect(await done.get()).toBe(42);
    expect(done.cancel(false)).toBe(false);
    const failed = new FutureTask({
        call() {
            throw new IllegalArgumentException();
        },
    });
    failed.run();
    await expect(failed.get()).rejects.toBeInstanceOf(ExecutionException);

    const factory = {
        newThread: (target: Parameters<typeof Thread.prototype.$jdkInit>[0]) => new Thread(target),
    };
    const queue = new ArrayBlockingQueue(1);
    const pool = new ThreadPoolExecutor(1, 1, 0n, TimeUnit.MILLISECONDS, queue, factory);
    let start!: () => void;
    const started = new Promise<void>(resolve => {
        start = resolve;
    });
    let wasInterrupted = false;
    const first = pool.submit({
        async call() {
            start();
            try {
                await Thread.sleep(60000n);
            } catch (error) {
                wasInterrupted = error instanceof InterruptedException;
            }
            return 1;
        },
    });
    const second = pool.submit({ call: () => 2 });
    expect(() => pool.submit({ call: () => 3 })).toThrow(RejectedExecutionException);
    await started;
    expect(first.cancel(true)).toBe(true);
    await expect(first.get()).rejects.toBeInstanceOf(CancellationException);
    expect(await second.get()).toBe(2);
    expect(wasInterrupted).toBe(true);
    pool.shutdown();
});

test('failed JVM casts are catchable as the Java class', () => {
    expect(() => checkCast({}, ArrayList)).toThrow(ClassCastException);
    expect(() => checkCastInterface({}, Future)).toThrow(ClassCastException);
    expect(() => checkCastString(42)).toThrow(ClassCastException);
    expect(checkCastInterface(null, Future)).toBeNull();
});

test('Float.parseFloat rounds decimal and hexadecimal inputs directly to binary32', () => {
    const bits = (s: string) => Float.floatToRawIntBits(Float.parseFloat(s)) >>> 0;
    expect(bits('1.000000059604644775390625')).toBe(0x3f800000);
    expect(bits('1.000000059604644775390625000000001')).toBe(0x3f800001);
    expect(bits('1.000000178813934326171874999999999')).toBe(0x3f800001);
    expect(bits(' 0x1.00000100000000000001p0F\t')).toBe(0x3f800001);
    expect(bits('0x1p-150')).toBe(0);
    expect(bits('0x1.000001p-150')).toBe(1);
    expect(bits('-1e-100')).toBe(0x80000000);
    expect(bits('340282356779733661637539395458142568447')).toBe(0x7f7fffff);
    expect(bits('340282356779733661637539395458142568448')).toBe(0x7f800000);
    expect(() => Float.parseFloat('3e')).toThrow(NumberFormatException);
    expect(() => Float.parseFloat('1\nf')).toThrow(NumberFormatException);
    expect(() => Float.parseFloat(null)).toThrow(NullPointerException);
});

test('Integer.decode applies radix prefixes, sign, bounds and the Integer cache', () => {
    expect(Integer.decode('+#7f')).toBe(Integer.valueOf(127));
    expect(Integer.decode('-0x80000000').intValue()).toBe(-2147483648);
    expect(Integer.decode('010').intValue()).toBe(8);
    expect(Integer.decode('１２').intValue()).toBe(12);
    for (const bad of ['08', '42x', '#-1', '0x80000000', ' 2', '']) {
        expect(() => Integer.decode(bad)).toThrow(NumberFormatException);
    }
    expect(() => Integer.parseInt(null)).toThrow(NumberFormatException);
});

test('reflection allocates JVM arrays and returns a new array of enum constants each time', () => {
    expect(ReflectArray.newInstance(Integer.TYPE, 2)).toEqual(new Int32Array(2));
    expect(ReflectArray.newInstance(Class.literal('[I'), 2)).toEqual([null, null]);
    expect(() => ReflectArray.newInstance(Class.literal('void'), 1)).toThrow(IllegalArgumentException);
    expect(() => ReflectArray.newInstance(Integer.TYPE, -1)).toThrow(NegativeArraySizeException);
    expect(() => ReflectArray.newInstance(null, 1)).toThrow(NullPointerException);
    expect(Integer.TYPE.getEnumConstants()).toBeNull();
    const constants = [{}, {}];
    Class.describe(null, 'test.Colour', {
        isEnum: true,
        methods: [['values', '()[Ltest/Colour;', () => constants, 9]],
    });
    const cls = Class.literal('test.Colour');
    cls.getEnumConstants()!.pop();
    expect(cls.getEnumConstants()).toEqual(constants);
});

test('changing Calendar zones preserves the instant across midnight and DST transitions', () => {
    const instant = BigInt(Date.UTC(2024, 3, 30, 23, 30));
    const calendar = Calendar.getInstance(TimeZone.getTimeZone('UTC'));
    calendar.setTime(new JavaDate(instant));
    expect(calendar.get(2)).toBe(3);
    calendar.setTimeZone(TimeZone.getTimeZone('Europe/London'));
    expect(calendar.get(2)).toBe(4);
    expect(calendar.get(11)).toBe(0);
    expect(calendar.getTime().getTime()).toBe(instant);
    calendar.clear();
    calendar.set(2024, 2, 31, 1, 30, 0);
    expect(calendar.getTime().getTime()).toBe(BigInt(Date.UTC(2024, 2, 31, 1, 30)));
    calendar.set(2024, 9, 27, 1, 30, 0);
    expect(calendar.getTime().getTime()).toBe(BigInt(Date.UTC(2024, 9, 27, 1, 30)));
    calendar.clear();
    calendar.set(2024, 4, 1, 12, 0, 0);
    calendar.setTimeZone(TimeZone.getTimeZone('GMT+05:30'));
    expect(calendar.getTime().getTime()).toBe(BigInt(Date.UTC(2024, 4, 1, 6, 30)));
});

test('Throwable cause constructors initialize generated subclasses', () => {
    const cause = new Throwable('broken');
    const error = new Throwable();
    error.$jdkInit(cause);
    expect(error.getCause()).toBe(cause);
    expect(error.getMessage()).toBe(cause.toString());
});

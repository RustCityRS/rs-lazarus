import { expect, test } from 'bun:test';
import { Class } from '../src/java/lang/Class';
import { Integer } from '../src/java/lang/Integer';

test('reflection reads and writes the original JVM bits of decoded counters', () => {
    class Counters {
        elapsed = 0;
        ticks = 0n;
    }
    Class.describe(Counters, 'test.Counters', {
        fields: [
            ['i', 'elapsed', 'I', [3, -1431655765]],
            ['j', 'ticks', 'J', [3n, -6148914691236517205n]],
        ],
    });
    const cls = Class.forName('test.Counters');
    const int = cls.getDeclaredField('i')!;
    const long = cls.getDeclaredFields().find((f) => f?.name === 'j')!;
    const counters = new Counters();

    for (const value of [0, 1, -1, 0x7fffffff, -0x80000000]) {
        counters.elapsed = value;
        const raw = Math.imul(value, 3);
        expect(int.get(counters)).toBe(raw);
        expect(int.getInt(counters)).toBe(raw);
        counters.elapsed = 0;
        int.set(counters, Integer.valueOf(raw));
        expect(counters.elapsed).toBe(value);
    }
    for (const value of [0n, 1n, -1n, (1n << 63n) - 1n, -(1n << 63n)]) {
        counters.ticks = value;
        const raw = BigInt.asIntN(64, value * 3n);
        expect(long.getLong(counters)).toBe(raw);
        counters.ticks = 0n;
        long.setLong(counters, raw);
        expect(counters.ticks).toBe(value);
    }
});

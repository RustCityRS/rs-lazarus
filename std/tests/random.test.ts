import { expect, spyOn, test } from 'bun:test';
import { System } from '../src/java/lang/System';
import { Random } from '../src/java/util/Random';

test('java.util.Random nextInt matches Java 8 after construction and reseeding', () => {
    // Java 8u452, starting at 1 and accumulating 8192 nextInt() results with hash = 31 * hash + result.
    const sequences: [bigint, number][] = [
        [0n, -965244754], [1n, 1467969394], [-1n, -295710453],
        [-0x8000000000000000n, -965244754], [0x7fffffffffffffffn, -295710453],
        [0x5deece66dn, 458998165], [-0x123456789abcdefn, -304362246],
    ];
    const reused = new Random(17n);
    for (const [seed, expected] of sequences) {
        reused.setSeed(seed);
        for (const random of [reused, new Random(seed)]) {
            let hash = 1;
            for (let i = 0; i < 8192; i++) hash = (Math.imul(hash, 31) + random.nextInt()) | 0;
            expect(hash).toBe(expected);
        }
    }
});

test('java.util.Random.next returns the requested high bits of successive seeds', () => {
    class Bits extends Random {
        draw(bits: number): number {
            return this.next(bits);
        }
    }
    const random = new Bits(0n);
    expect([1, 16, 31, 32, 2, 24, 8, 30].map(bits => random.draw(bits))).toEqual([
        1, 54489, 516548029, -1690734402, 2, 5185008, 140, 125634880,
    ]);
});

test('unseeded java.util.Random instances use distinct seeds at the same clock reading', () => {
    const clock = spyOn(System, 'nanoTime').mockReturnValue(0n);
    try {
        const first = new Random();
        const second = new Random();
        expect([first.nextInt(), first.nextInt()]).not.toEqual([second.nextInt(), second.nextInt()]);
        expect(clock).toHaveBeenCalledTimes(2);
    } finally {
        clock.mockRestore();
    }
});

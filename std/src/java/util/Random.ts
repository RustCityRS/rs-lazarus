import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';
import { System } from '../lang/System';

const MULTIPLIER = 0x5deece66d;
const MULTIPLIER_HIGH = Math.floor(MULTIPLIER / 0x10000);

// java.util.Random
export class Random {
    // java.util.Random.seedUniquifier:Ljava/util/concurrent/atomic/AtomicLong;
    private static seedUniquifier = 8682522807148012n;
    // java.util.Random.seed:Ljava/util/concurrent/atomic/AtomicLong; split into its low 16 and high 32 bits.
    private seedLow = 0;
    private seedHigh = 0;

    // java.util.Random.<init>()V
    // java.util.Random.<init>(J)V
    constructor(seed?: bigint) {
        if (seed === undefined) {
            Random.seedUniquifier = BigInt.asIntN(64, Random.seedUniquifier * 181783497276652981n);
            seed = Random.seedUniquifier ^ System.nanoTime();
        }
        this.setSeed(seed);
    }

    // java.util.Random.setSeed(J)V
    setSeed(seed: bigint): void {
        this.haveNextNextGaussian = false;
        const scrambled = Number(BigInt.asUintN(48, seed ^ BigInt(MULTIPLIER)));
        this.seedLow = scrambled & 0xffff;
        this.seedHigh = Math.floor(scrambled / 0x10000) | 0;
    }

    // java.util.Random.next(I)I
    protected next(bits: number): number {
        // The low product fits in 32 unsigned bits. Carry its upper 16 into the high word.
        const low = this.seedLow * (MULTIPLIER & 0xffff) + 0xb;
        this.seedHigh = (Math.imul(this.seedHigh, MULTIPLIER)
            + Math.imul(this.seedLow, MULTIPLIER_HIGH) + (low >>> 16)) | 0;
        this.seedLow = low & 0xffff;
        const seed = (this.seedHigh >>> 0) * 0x10000 + this.seedLow;
        return Math.floor(seed / 2 ** ((48 - bits) & 63)) | 0;
    }

    // java.util.Random.nextInt()I
    // java.util.Random.nextInt(I)I
    nextInt(bound?: number): number {
        if (bound === undefined) {
            return this.next(32);
        }
        if (bound <= 0) {
            throw new IllegalArgumentException('bound must be positive');
        }
        if ((bound & (bound - 1)) === 0) {
            return Math.floor(this.next(31) / (0x80000000 / bound));
        }
        let bits: number, value: number;
        do {
            bits = this.next(31);
            value = bits % bound;
        } while (((bits - value + bound - 1) | 0) < 0);
        return value;
    }

    // java.util.Random.nextLong()J
    nextLong(): bigint {
        return BigInt.asIntN(64, (BigInt(this.next(32)) << 32n) + BigInt(this.next(32)));
    }

    // java.util.Random.nextBoolean()Z
    nextBoolean(): boolean {
        return this.next(1) !== 0;
    }

    // java.util.Random.nextFloat()F
    nextFloat(): number {
        return this.next(24) / (1 << 24);
    }

    // java.util.Random.nextDouble()D: 26 high bits then 27 low bits, over 2^53
    nextDouble(): number {
        return (this.next(26) * 0x8000000 + this.next(27)) / 2 ** 53;
    }

    private nextNextGaussian = 0;
    private haveNextNextGaussian = false;

    // java.util.Random.nextGaussian()D: the polar method, keeping the second value for next time
    nextGaussian(): number {
        if (this.haveNextNextGaussian) {
            this.haveNextNextGaussian = false;
            return this.nextNextGaussian;
        }
        let v1: number;
        let v2: number;
        let s: number;
        do {
            v1 = 2 * this.nextDouble() - 1;
            v2 = 2 * this.nextDouble() - 1;
            s = v1 * v1 + v2 * v2;
        } while (s >= 1 || s === 0);
        const multiplier = Math.sqrt((-2 * Math.log(s)) / s);
        this.nextNextGaussian = v2 * multiplier;
        this.haveNextNextGaussian = true;
        return v1 * multiplier;
    }

    // java.util.Random.nextBytes([B)V
    nextBytes(bytes: Int8Array | null): void {
        if (bytes === null) {
            throw new NullPointerException();
        }
        for (let i = 0; i < bytes.length;) {
            let word = this.nextInt();
            for (let n = Math.min(4, bytes.length - i); n > 0; n--) {
                bytes[i++] = word;
                word >>= 8;
            }
        }
    }
}

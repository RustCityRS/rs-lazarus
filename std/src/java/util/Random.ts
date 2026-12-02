const MULTIPLIER = 0x5deece66dn;
const ADDEND = 0xbn;
const MASK = (1n << 48n) - 1n;

// java.util.Random
export class Random {
    // java.util.Random.seed:Ljava/util/concurrent/atomic/AtomicLong;
    private seed: bigint;

    // java.util.Random.<init>()V
    // java.util.Random.<init>(J)V
    constructor(seed?: bigint) {
        const initial = seed ?? BigInt(globalThis.Date.now());
        this.seed = (initial ^ MULTIPLIER) & MASK;
    }

    // java.util.Random.setSeed(J)V
    setSeed(seed: bigint): void {
        this.seed = (seed ^ MULTIPLIER) & MASK;
    }

    // java.util.Random.next(I)I
    private next(bits: number): number {
        this.seed = (this.seed * MULTIPLIER + ADDEND) & MASK;
        return Number(this.seed >> BigInt(48 - bits)) | 0;
    }

    // java.util.Random.nextInt()I
    nextInt(): number {
        return this.next(32);
    }
}

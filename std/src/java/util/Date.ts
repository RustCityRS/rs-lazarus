import { requireNonNull } from '../../jvm';

// java.util.Date
export class Date {
    // java.util.Date.fastTime:J
    private readonly timeMs: number | bigint;

    // java.util.Date.<init>()V
    // java.util.Date.<init>(J)V
    constructor(time?: bigint | number) {
        if (time === undefined) {
            this.timeMs = globalThis.Date.now();
        } else {
            this.timeMs = time;
        }
    }

    // java.util.Date.before(Ljava/util/Date;)Z
    before(other: Date | null): boolean {
        return this.timeMs < requireNonNull(other).timeMs;
    }

    // java.util.Date.after(Ljava/util/Date;)Z
    after(other: Date | null): boolean {
        return this.timeMs > requireNonNull(other).timeMs;
    }

    // java.util.Date.getYear()I
    getYear(): number {
        return new globalThis.Date(Number(this.timeMs)).getFullYear() - 1900;
    }

    // java.util.Date.getTime()J
    getTime(): bigint {
        return typeof this.timeMs === 'bigint' ? this.timeMs : BigInt(Math.trunc(this.timeMs));
    }
}

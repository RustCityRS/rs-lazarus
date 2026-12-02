// java.util.Date
export class Date {
    // java.util.Date.fastTime:J
    private readonly timeMs: number;

    // java.util.Date.<init>()V
    // java.util.Date.<init>(J)V
    constructor(time?: bigint | number) {
        if (time === undefined) {
            this.timeMs = globalThis.Date.now();
        } else {
            this.timeMs = typeof time === 'bigint' ? Number(time) : time;
        }
    }

    // java.util.Date.getTime()J
    getTime(): bigint {
        return BigInt(Math.trunc(this.timeMs));
    }
}

// Copied by rs-lazarus from its std/src/java/util/Date.ts into the Old School RuneScape (rev 104)
// client (built 2016-01-05), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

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

    // java.util.Date.getTime()J
    getTime(): bigint {
        return typeof this.timeMs === 'bigint' ? this.timeMs : BigInt(Math.trunc(this.timeMs));
    }
}

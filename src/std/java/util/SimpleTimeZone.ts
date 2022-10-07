// Copied by rs-lazarus from its std/src/java/util/SimpleTimeZone.ts into the Old School RuneScape
// (rev 209) client (built 2022-10-07), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import { TimeZone } from './TimeZone';
import type { Date } from './Date';

// java.util.SimpleTimeZone
export class SimpleTimeZone extends TimeZone {
    // java.util.SimpleTimeZone.<init>(ILjava/lang/String;)V
    constructor(private readonly rawOffset: number, id: string | null) {
        super(requireNonNull(id), rawOffset === 0, rawOffset);
    }

    // java.util.SimpleTimeZone.getRawOffset()I
    override getRawOffset(): number {
        return this.rawOffset;
    }

    // java.util.SimpleTimeZone.useDaylightTime()Z
    override useDaylightTime(): boolean {
        return false;
    }

    // java.util.SimpleTimeZone.inDaylightTime(Ljava/util/Date;)Z
    override inDaylightTime(_date: Date | null): boolean {
        return false;
    }
}

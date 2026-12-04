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

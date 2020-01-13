// Copied by rs-lazarus from its std/src/java/util/Calendar.ts into the Old School RuneScape (rev
// 188) client (built 2020-01-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import { Date as UtilDate } from './Date';
import { TimeZone } from './TimeZone';

// java.util.Calendar
export class Calendar {
    protected date: globalThis.Date;
    private zone: TimeZone | null;
    private pendingFields?: globalThis.Date;

    // java.util.Calendar.<init>(Ljava/util/TimeZone;)V
    protected constructor(zone?: TimeZone | null) {
        this.date = new globalThis.Date();
        this.zone = zone ?? TimeZone.getDefault();
    }

    // java.util.Calendar.getInstance()Ljava/util/Calendar;
    // java.util.Calendar.getInstance(Ljava/util/TimeZone;)Ljava/util/Calendar;
    static getInstance(zone?: TimeZone | null): Calendar {
        return new Calendar(zone);
    }

    // java.util.Calendar.setTimeZone(Ljava/util/TimeZone;)V
    setTimeZone(zone: TimeZone | null): void {
        this.zone = zone;
    }

    // Converts this calendar's instant into its local fields for Calendar.get and set.
    private localFields(): globalThis.Date {
        const zone = requireNonNull(this.zone);
        const millis = this.date.getTime();
        return zone.utc ? this.date : new globalThis.Date(millis + zone.offsetAt(millis));
    }

    // GregorianCalendar resolves ambiguous wall times to the later instant, and rolls DST gaps forward.
    private resolveTime(): void {
        const local = this.pendingFields;
        if (local === undefined) {
            return;
        }
        const zone = requireNonNull(this.zone);
        const wallTime = local.getTime();
        this.pendingFields = undefined;
        if (zone.fixedOffset !== undefined) {
            this.date = zone.fixedOffset === 0 ? local : new globalThis.Date(wallTime - zone.fixedOffset);
            return;
        }
        const before = zone.offsetAt(wallTime - 86400000);
        const after = zone.offsetAt(wallTime + 86400000);
        if (before === after) {
            this.date = new globalThis.Date(wallTime - before);
            return;
        }
        const later = wallTime - Math.min(before, after);
        const earlier = wallTime - Math.max(before, after);
        const earlierMatches = earlier + zone.offsetAt(earlier) === wallTime;
        const laterMatches = later + zone.offsetAt(later) === wallTime;
        this.date = new globalThis.Date(earlierMatches && !laterMatches ? earlier : later);
    }

    // java.util.Calendar.setTime(Ljava/util/Date;)V
    setTime(date: UtilDate | null): void {
        this.date = new globalThis.Date(Number(requireNonNull(date).getTime()));
        this.pendingFields = undefined;
    }

    // java.util.Calendar.getTime()Ljava/util/Date;
    getTime(): UtilDate {
        this.resolveTime();
        return new UtilDate(BigInt(this.date.getTime()));
    }

    // java.util.Calendar.setTimeInMillis(J)V
    setTimeInMillis(millis: bigint): void {
        this.date = new globalThis.Date(Number(millis));
        this.pendingFields = undefined;
    }

    // java.util.Calendar.getTimeInMillis()J
    getTimeInMillis(): bigint {
        this.resolveTime();
        return BigInt(this.date.getTime());
    }

    // java.util.Calendar.clear()V
    clear(): void {
        this.pendingFields = new globalThis.Date(0);
    }

    // java.util.Calendar.set(II)V
    // java.util.Calendar.set(III)V
    // java.util.Calendar.set(IIIIII)V
    set(
        fieldOrYear: number,
        valueOrMonth: number,
        day?: number,
        hour?: number,
        minute?: number,
        second?: number,
    ): void {
        const local = this.pendingFields ?? new globalThis.Date(this.localFields().getTime());
        if (day !== undefined) {
            local.setUTCFullYear(fieldOrYear, valueOrMonth, day);
            if (hour !== undefined && minute !== undefined && second !== undefined) {
                local.setUTCHours(hour, minute, second);
            }
        } else {
            switch (fieldOrYear) {
                case 1:
                    local.setUTCFullYear(valueOrMonth);
                    break;
                case 2:
                    local.setUTCMonth(valueOrMonth);
                    break;
                case 5:
                    local.setUTCDate(valueOrMonth);
                    break;
                case 11:
                    local.setUTCHours(valueOrMonth);
                    break;
                case 12:
                    local.setUTCMinutes(valueOrMonth);
                    break;
                case 13:
                    local.setUTCSeconds(valueOrMonth);
                    break;
                case 14:
                    local.setUTCMilliseconds(valueOrMonth);
                    break;
                default:
                    return;
            }
        }
        this.pendingFields = local;
    }

    // java.util.Calendar.get(I)I
    get(field: number): number {
        this.resolveTime();
        const d = this.localFields();
        switch (field | 0) {
            case 1:
                return d.getUTCFullYear() | 0;
            case 2:
                return d.getUTCMonth() | 0;
            case 5:
                return d.getUTCDate() | 0;
            case 7:
                return (d.getUTCDay() + 1) | 0;
            case 11:
                return d.getUTCHours() | 0;
            case 12:
                return d.getUTCMinutes() | 0;
            case 13:
                return d.getUTCSeconds() | 0;
            case 14:
                return d.getUTCMilliseconds() | 0;
            default:
                return 0;
        }
    }
}

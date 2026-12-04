import { Date as UtilDate } from './Date';
import type { TimeZone } from './TimeZone';

// java.util.Calendar
export class Calendar {
    protected date: globalThis.Date;
    protected readonly utc: boolean;

    // java.util.Calendar.<init>(Ljava/util/TimeZone;)V
    protected constructor(zone?: TimeZone | null) {
        this.date = new globalThis.Date();
        this.utc = zone ? zone.utc : false;
    }

    // java.util.Calendar.getInstance()Ljava/util/Calendar;
    // java.util.Calendar.getInstance(Ljava/util/TimeZone;)Ljava/util/Calendar;
    static getInstance(zone?: TimeZone | null): Calendar {
        return new Calendar(zone);
    }

    // java.util.Calendar.setTime(Ljava/util/Date;)V
    setTime(date: UtilDate | null): void {
        if (date === null) {
            throw new TypeError('NullPointerException');
        }
        this.date = new globalThis.Date(Number(date.getTime()));
    }

    // java.util.Calendar.getTime()Ljava/util/Date;
    getTime(): UtilDate {
        return new UtilDate(BigInt(this.date.getTime()));
    }

    // java.util.Calendar.clear()V
    clear(): void {
        this.date = new globalThis.Date(0);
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
        if (day !== undefined && hour !== undefined && minute !== undefined && second !== undefined) {
            if (this.utc) {
                this.date.setUTCFullYear(fieldOrYear | 0, valueOrMonth | 0, day | 0);
                this.date.setUTCHours(hour | 0, minute | 0, second | 0);
            } else {
                this.date.setFullYear(fieldOrYear | 0, valueOrMonth | 0, day | 0);
                this.date.setHours(hour | 0, minute | 0, second | 0);
            }
            return;
        }
        if (day !== undefined) {
            if (this.utc) {
                this.date.setUTCFullYear(fieldOrYear | 0, valueOrMonth | 0, day | 0);
            } else {
                this.date.setFullYear(fieldOrYear | 0, valueOrMonth | 0, day | 0);
            }
            return;
        }
        const field = fieldOrYear | 0;
        const value = valueOrMonth | 0;
        switch (field) {
            case 1:
                if (this.utc) {
                    this.date.setUTCFullYear(value);
                } else {
                    this.date.setFullYear(value);
                }
                break;
            case 2:
                if (this.utc) {
                    this.date.setUTCMonth(value);
                } else {
                    this.date.setMonth(value);
                }
                break;
            case 5:
                if (this.utc) {
                    this.date.setUTCDate(value);
                } else {
                    this.date.setDate(value);
                }
                break;
            case 11:
                if (this.utc) {
                    this.date.setUTCHours(value);
                } else {
                    this.date.setHours(value);
                }
                break;
            case 12:
                if (this.utc) {
                    this.date.setUTCMinutes(value);
                } else {
                    this.date.setMinutes(value);
                }
                break;
            case 13:
                if (this.utc) {
                    this.date.setUTCSeconds(value);
                } else {
                    this.date.setSeconds(value);
                }
                break;
            case 14:
                if (this.utc) {
                    this.date.setUTCMilliseconds(value);
                } else {
                    this.date.setMilliseconds(value);
                }
                break;
        }
    }

    // java.util.Calendar.get(I)I
    get(field: number): number {
        const d = this.date;
        switch (field | 0) {
            case 1:
                return (this.utc ? d.getUTCFullYear() : d.getFullYear()) | 0;
            case 2:
                return (this.utc ? d.getUTCMonth() : d.getMonth()) | 0;
            case 5:
                return (this.utc ? d.getUTCDate() : d.getDate()) | 0;
            case 7:
                return ((this.utc ? d.getUTCDay() : d.getDay()) + 1) | 0;
            case 11:
                return (this.utc ? d.getUTCHours() : d.getHours()) | 0;
            case 12:
                return (this.utc ? d.getUTCMinutes() : d.getMinutes()) | 0;
            case 13:
                return (this.utc ? d.getUTCSeconds() : d.getSeconds()) | 0;
            case 14:
                return (this.utc ? d.getUTCMilliseconds() : d.getMilliseconds()) | 0;
            default:
                return 0;
        }
    }
}

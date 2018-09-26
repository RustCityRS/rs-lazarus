// Copied by rs-lazarus from its std/src/java/util/TimeZone.ts into the Old School RuneScape (rev
// 176) client (built 2018-09-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import type { Date as JavaDate } from './Date';

// java.util.TimeZone
export class TimeZone {
    private formatter?: Intl.DateTimeFormat;

    // Constructs the host-backed equivalent of java.util.TimeZone.
    constructor(readonly id: string, readonly utc: boolean, readonly fixedOffset?: number) {
    }

    // java.util.TimeZone.getID()Ljava/lang/String;
    getID(): string {
        return this.id;
    }

    // java.util.TimeZone.getOffset(J)I
    offsetAt(millis: number): number {
        if (this.fixedOffset !== undefined || this.utc) {
            return this.fixedOffset ?? 0;
        }
        if (this.id === 'LOCAL') {
            return -new Date(millis).getTimezoneOffset() * 60000;
        }
        this.formatter ??= new Intl.DateTimeFormat('en', { timeZone: this.id, timeZoneName: 'longOffset' });
        const offset = this.formatter.formatToParts(millis).find(part => part.type === 'timeZoneName')!.value;
        const match = /GMT([+-])(\d\d):(\d\d)(?::(\d\d))?/.exec(offset);
        return match ? (match[1] === '-' ? -1 : 1) * (Number(match[2]) * 3600 + Number(match[3]) * 60 + Number(match[4] ?? 0)) * 1000 : 0;
    }

    // java.util.TimeZone.getRawOffset()I
    getRawOffset(): number {
        const year = new Date().getFullYear();
        return Math.min(this.offsetAt(Date.UTC(year, 0, 1)), this.offsetAt(Date.UTC(year, 6, 1)));
    }

    // java.util.TimeZone.useDaylightTime()Z
    useDaylightTime(): boolean {
        const year = new Date().getFullYear();
        return this.offsetAt(Date.UTC(year, 0, 1)) !== this.offsetAt(Date.UTC(year, 6, 1));
    }

    // java.util.TimeZone.inDaylightTime(Ljava/util/Date;)Z
    inDaylightTime(date: JavaDate | null): boolean {
        return this.offsetAt(Number(requireNonNull(date).getTime())) !== this.getRawOffset();
    }

    // java.util.TimeZone.getTimeZone(Ljava/lang/String;)Ljava/util/TimeZone;
    static getTimeZone(id: string | null): TimeZone {
        const name = requireNonNull(id);
        if (name === 'GMT' || name === 'UTC') {
            return new TimeZone(name, true, 0);
        }
        const offset = /^GMT([+-])(\d{1,2})(?::?(\d\d))?$/.exec(name);
        if (offset && Number(offset[2]) < 24 && Number(offset[3] ?? 0) < 60) {
            const minutes = Number(offset[2]) * 60 + Number(offset[3] ?? 0);
            return new TimeZone('GMT' + offset[1] + offset[2].padStart(2, '0') + ':' + (offset[3] ?? '00'), minutes === 0, (offset[1] === '-' ? -1 : 1) * minutes * 60000);
        }
        try {
            new Intl.DateTimeFormat('en', { timeZone: name });
            return new TimeZone(name, false);
        } catch {
            return new TimeZone('GMT', true, 0);
        }
    }

    // java.util.TimeZone.getDefault()Ljava/util/TimeZone;
    static getDefault(): TimeZone {
        return new TimeZone('LOCAL', false);
    }
}

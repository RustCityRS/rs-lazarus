// Copied by rs-lazarus from its std/src/java/text/SimpleDateFormat.ts into the Old School RuneScape
// (rev 225) client (built 2024-09-02), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import { Date as JavaDate } from '../util/Date';
import type { Locale } from '../util/Locale';
import { TimeZone } from '../util/TimeZone';
import { ParseException } from './ParseException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';

// java.text.SimpleDateFormat
export class SimpleDateFormat {
    private zone = TimeZone.getDefault();
    private pattern: string;
    private lenient = true;
    private parser?: { regex: RegExp; fields: string[] };
    private readonly centuryStart: Date;

    // java.text.SimpleDateFormat.<init>(Ljava/lang/String;)V
    // java.text.SimpleDateFormat.<init>(Ljava/lang/String;Ljava/util/Locale;)V
    constructor(pattern: string | null, private readonly locale?: Locale | null) {
        this.pattern = requireNonNull(pattern);
        this.centuryStart = new Date();
        this.centuryStart.setFullYear(this.centuryStart.getFullYear() - 80);
    }

    // java.text.SimpleDateFormat.applyPattern(Ljava/lang/String;)V
    applyPattern(pattern: string | null): void {
        this.pattern = requireNonNull(pattern);
        this.parser = undefined;
    }

    // java.text.DateFormat.setTimeZone(Ljava/util/TimeZone;)V
    setTimeZone(zone: TimeZone | null): void {
        this.zone = requireNonNull(zone);
    }

    // java.text.DateFormat.setLenient(Z)V
    setLenient(lenient: boolean): void {
        this.lenient = lenient;
    }

    // java.text.DateFormat.parse(Ljava/lang/String;)Ljava/util/Date;
    parse(input: string | null): JavaDate {
        const text = requireNonNull(input);
        const { regex, fields } = this.parser ??= parsePattern(this.pattern);
        const match = regex.exec(text);
        const failure = () => new ParseException('Unparseable date: "' + text + '"', 0);
        if (!match) {
            throw failure();
        }
        let year = 1970;
        let month = 1;
        let day = 1;
        let hour = 0;
        let minute = 0;
        let second = 0;
        let millis = 0;
        let offset: number | undefined;
        let shortYear = false;
        let afternoon = false;
        for (let i = 0; i < fields.length; i++) {
            const field = fields[i];
            const value = match[i + 1];
            const n = Number(value);
            switch (field[0]) {
                case 'y':
                    shortYear = field.length <= 2 && /^\d{2}$/.test(value);
                    year = shortYear ? Math.floor(this.centuryStart.getFullYear() / 100) * 100 + n : n;
                    break;
                case 'M': case 'L':
                    month = n;
                    break;
                case 'd':
                    day = n;
                    break;
                case 'k':
                    hour = n === 24 ? 0 : n;
                    break;
                case 'h':
                    hour = n === 12 ? 0 : n;
                    break;
                case 'H': case 'K':
                    hour = n;
                    break;
                case 'm':
                    minute = n;
                    break;
                case 's':
                    second = n;
                    break;
                case 'S':
                    millis = n;
                    break;
                case 'a':
                    afternoon = value.toUpperCase() === 'PM';
                    break;
                case 'X': case 'Z': case 'z': {
                    const parts = /([+-])(\d{2})(?::?(\d{2}))?/.exec(value);
                    if (parts && (Number(parts[2]) > 23 || Number(parts[3] ?? 0) > 59)) {
                        throw failure();
                    }
                    offset = parts ? (parts[1] === '-' ? -1 : 1) * (Number(parts[2]) * 60 + Number(parts[3] ?? 0)) * 60000 : 0;
                    break;
                }
            }
        }
        if (afternoon) {
            hour += 12;
        }
        const wall = new Date(0);
        wall.setUTCFullYear(year, month - 1, day);
        wall.setUTCHours(hour, minute, second, millis);
        if (!Number.isFinite(wall.getTime()) || (!this.lenient && (wall.getUTCFullYear() !== year ||
            wall.getUTCMonth() !== month - 1 || wall.getUTCDate() !== day || wall.getUTCHours() !== hour ||
            wall.getUTCMinutes() !== minute || wall.getUTCSeconds() !== second || wall.getUTCMilliseconds() !== millis))) {
            throw failure();
        }
        const instant = () => {
            const t = wall.getTime();
            return t - (offset ?? this.zone.offsetAt(t - this.zone.getRawOffset()));
        };
        if (shortYear && instant() < this.centuryStart.getTime()) {
            wall.setUTCFullYear(year + 100);
        }
        return new JavaDate(instant());
    }

    // java.text.DateFormat.format(Ljava/util/Date;)Ljava/lang/String;
    format(date: JavaDate | null): string {
        const time = Number(requireNonNull(date).getTime());
        const fixed = this.zone.fixedOffset;
        const instant = new Date(time + (fixed ?? 0));
        const timeZone = fixed !== undefined ? 'UTC' : this.zone.id === 'LOCAL' ? undefined : this.zone.id;
        const tag = this.locale?.tag || 'en';
        const part = (options: Intl.DateTimeFormatOptions, name: Intl.DateTimeFormatPartTypes, lang = tag) =>
            new Intl.DateTimeFormat(lang, { ...options, timeZone }).formatToParts(instant).find(p => p.type === name)!.value;
        let quoted = false;
        let result = '';
        for (let i = 0; i < this.pattern.length;) {
            const c = this.pattern[i++];
            if (c === "'") {
                if (this.pattern[i] === "'") {
                    result += "'";
                    i++;
                } else {
                    quoted = !quoted;
                }
                continue;
            }
            if (quoted || !/[A-Za-z]/.test(c)) {
                result += c;
                continue;
            }
            const start = i - 1;
            while (this.pattern[i] === c) {
                i++;
            }
            const width = i - start;
            const pad = (n: number | string) => String(n).padStart(width, '0');
            switch (c) {
                case 'y': {
                    const year = part({ year: 'numeric' }, 'year');
                    result += width === 2 ? year.slice(-2) : pad(year);
                    break;
                }
                case 'M': case 'L':
                    result += width < 3 ? pad(part({ month: 'numeric' }, 'month')) : part({ month: width === 3 ? 'short' : 'long' }, 'month');
                    break;
                case 'd':
                    result += pad(part({ day: 'numeric' }, 'day'));
                    break;
                case 'E':
                    result += part({ weekday: width < 4 ? 'short' : 'long' }, 'weekday');
                    break;
                case 'H': case 'k': case 'h': case 'K': {
                    const cycle = ({ H: 'h23', k: 'h24', h: 'h12', K: 'h11' } as const)[c];
                    result += pad(Number(part({ hour: 'numeric', hourCycle: cycle }, 'hour')));
                    break;
                }
                case 'm':
                    result += pad(part({ hour: 'numeric', minute: 'numeric' }, 'minute').replace(/^0(?=\d)/, ''));
                    break;
                case 's':
                    result += pad(part({ minute: 'numeric', second: 'numeric' }, 'second').replace(/^0(?=\d)/, ''));
                    break;
                case 'S':
                    result += pad(instant.getUTCMilliseconds());
                    break;
                case 'a':
                    result += part({ hour: 'numeric', hour12: true }, 'dayPeriod');
                    break;
                case 'G':
                    result += part({ era: width >= 4 ? 'long' : 'short' }, 'era');
                    break;
                case 'z':
                    result += part({ timeZoneName: width >= 4 ? 'long' : 'short' }, 'timeZoneName');
                    break;
                case 'X': case 'Z': {
                    const minutes = Math.trunc(this.zone.offsetAt(time) / 60000);
                    const absolute = Math.abs(minutes);
                    const offset = (minutes < 0 ? '-' : '+') + String(Math.floor(absolute / 60)).padStart(2, '0') + ':' + String(absolute % 60).padStart(2, '0');
                    result += c === 'Z' ? offset.replace(':', '') : offset === '+00:00' ? 'Z'
                        : width === 1 ? offset.slice(0, 3) : width === 2 ? offset.replace(':', '') : offset;
                    break;
                }
                default:
                    throw new IllegalArgumentException('Unsupported date pattern letter ' + c);
            }
        }
        if (quoted) {
            throw new IllegalArgumentException('Unterminated date pattern quote');
        }
        return result;
    }
}

// Compile the numeric calendar fields used by java.text.SimpleDateFormat only when parsing is requested.
function parsePattern(pattern: string): { regex: RegExp; fields: string[] } {
    let source = '^';
    const fields: string[] = [];
    let quoted = false;
    const escape = (c: string) => c.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    for (let i = 0; i < pattern.length;) {
        const c = pattern[i++];
        if (c === "'") {
            if (pattern[i] === "'") {
                source += "'";
                i++;
            } else {
                quoted = !quoted;
            }
        } else if (quoted || !/[A-Za-z]/.test(c)) {
            source += escape(c);
        } else {
            const start = i - 1;
            while (pattern[i] === c) {
                i++;
            }
            const field = pattern.slice(start, i);
            fields.push(field);
            if ('yMLdkhHKmsS'.includes(c)) {
                const adjacent = i < pattern.length && 'yMLdkhHKmsS'.includes(pattern[i]);
                source += adjacent ? '(\\d{' + field.length + '})' : '(-?\\d+)';
            } else if ('zZX'.includes(c)) {
                source += '((?:GMT|UTC)?[+-]\\d{2}(?::?\\d{2})?|GMT|UTC|Z)';
            } else if (c === 'a') {
                source += '(AM|PM)';
            } else {
                throw new IllegalArgumentException('Unsupported date parse field ' + c);
            }
        }
    }
    if (quoted) {
        throw new IllegalArgumentException('Unterminated date pattern quote');
    }
    return { regex: new RegExp(source, 'i'), fields };
}

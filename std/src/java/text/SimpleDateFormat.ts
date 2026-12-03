import { requireNonNull } from '../../jvm';
import type { Date as JavaDate } from '../util/Date';
import type { Locale } from '../util/Locale';
import { TimeZone } from '../util/TimeZone';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';

// java.text.SimpleDateFormat
export class SimpleDateFormat {
    private zone = TimeZone.getDefault();
    private pattern: string;

    // java.text.SimpleDateFormat.<init>(Ljava/lang/String;Ljava/util/Locale;)V
    constructor(pattern: string | null, private readonly locale: Locale | null) {
        this.pattern = requireNonNull(pattern);
    }

    // java.text.SimpleDateFormat.applyPattern(Ljava/lang/String;)V
    applyPattern(pattern: string | null): void {
        this.pattern = requireNonNull(pattern);
    }

    // java.text.DateFormat.setTimeZone(Ljava/util/TimeZone;)V
    setTimeZone(zone: TimeZone | null): void {
        this.zone = requireNonNull(zone);
    }

    // java.text.DateFormat.format(Ljava/util/Date;)Ljava/lang/String;
    format(date: JavaDate | null): string {
        const instant = new Date(Number(requireNonNull(date).getTime()));
        const timeZone = this.zone.id === 'LOCAL' ? undefined : this.zone.id;
        const tag = this.locale?.tag || 'en';
        const part = (options: Intl.DateTimeFormatOptions, name: Intl.DateTimeFormatPartTypes, lang = tag) =>
            new Intl.DateTimeFormat(lang, { ...options, timeZone }).formatToParts(instant).find(p => p.type === name)!.value;
        let quoted = false;
        let result = '';
        for (let i = 0; i < this.pattern.length;) {
            const c = this.pattern[i++];
            if (c === "'") {
                if (this.pattern[i] === "'") { result += "'"; i++; }
                else quoted = !quoted;
                continue;
            }
            if (quoted || !/[A-Za-z]/.test(c)) { result += c; continue; }
            const start = i - 1;
            while (this.pattern[i] === c) i++;
            const width = i - start;
            const pad = (n: number | string) => String(n).padStart(width, '0');
            switch (c) {
                case 'y': {
                    const year = part({ year: 'numeric' }, 'year');
                    result += width === 2 ? year.slice(-2) : pad(year);
                    break;
                }
                case 'M': case 'L': result += width < 3 ? pad(part({ month: 'numeric' }, 'month')) : part({ month: width === 3 ? 'short' : 'long' }, 'month'); break;
                case 'd': result += pad(part({ day: 'numeric' }, 'day')); break;
                case 'E': result += part({ weekday: width < 4 ? 'short' : 'long' }, 'weekday'); break;
                case 'H': case 'k': case 'h': case 'K': {
                    const cycle = ({ H: 'h23', k: 'h24', h: 'h12', K: 'h11' } as const)[c];
                    result += pad(Number(part({ hour: 'numeric', hourCycle: cycle }, 'hour')));
                    break;
                }
                case 'm': result += pad(part({ hour: 'numeric', minute: 'numeric' }, 'minute').replace(/^0(?=\d)/, '')); break;
                case 's': result += pad(part({ minute: 'numeric', second: 'numeric' }, 'second').replace(/^0(?=\d)/, '')); break;
                case 'S': result += pad(instant.getUTCMilliseconds()); break;
                case 'a': result += part({ hour: 'numeric', hour12: true }, 'dayPeriod'); break;
                case 'G': result += part({ era: width >= 4 ? 'long' : 'short' }, 'era'); break;
                case 'z': result += part({ timeZoneName: width >= 4 ? 'long' : 'short' }, 'timeZoneName'); break;
                case 'X': case 'Z': {
                    const offset = part({ timeZoneName: 'longOffset' }, 'timeZoneName', 'en').replace('GMT', '') || '+00:00';
                    result += c === 'Z' ? offset.replace(':', '') : offset === '+00:00' ? 'Z'
                        : width === 1 ? offset.slice(0, 3) : width === 2 ? offset.replace(':', '') : offset;
                    break;
                }
                default: throw new IllegalArgumentException('Unsupported date pattern letter ' + c);
            }
        }
        if (quoted) throw new IllegalArgumentException('Unterminated date pattern quote');
        return result;
    }
}

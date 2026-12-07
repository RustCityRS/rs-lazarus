import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import type { Locale } from '../util/Locale';
import { SimpleDateFormat } from './SimpleDateFormat';

// Java 8 en_US patterns (sun.text.resources.FormatData), indexed by style.
const DATE_PATTERNS = ['EEEE, MMMM d, yyyy', 'MMMM d, yyyy', 'MMM d, yyyy', 'M/d/yy'];
const TIME_PATTERNS = ['h:mm:ss a z', 'h:mm:ss a z', 'h:mm:ss a', 'h:mm a'];

function style(value: number): number {
    if (value < 0 || value > 3) {
        throw new IllegalArgumentException('Illegal style ' + value);
    }
    return value;
}

// java.text.DateFormat
// The factories hand back a SimpleDateFormat holding the style's pattern, as the JDK does.
export abstract class DateFormat {
    static readonly FULL = 0;
    static readonly LONG = 1;
    static readonly MEDIUM = 2;
    static readonly SHORT = 3;
    static readonly DEFAULT = 2;

    // java.text.DateFormat.getInstance()Ljava/text/DateFormat;
    static getInstance(): SimpleDateFormat {
        return DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT);
    }

    // java.text.DateFormat.getDateInstance(ILjava/util/Locale;)Ljava/text/DateFormat;
    static getDateInstance(dateStyle = DateFormat.DEFAULT, locale?: Locale | null): SimpleDateFormat {
        return new SimpleDateFormat(DATE_PATTERNS[style(dateStyle)], locale);
    }

    // java.text.DateFormat.getTimeInstance(ILjava/util/Locale;)Ljava/text/DateFormat;
    static getTimeInstance(timeStyle = DateFormat.DEFAULT, locale?: Locale | null): SimpleDateFormat {
        return new SimpleDateFormat(TIME_PATTERNS[style(timeStyle)], locale);
    }

    // java.text.DateFormat.getDateTimeInstance(IILjava/util/Locale;)Ljava/text/DateFormat;
    static getDateTimeInstance(dateStyle = DateFormat.DEFAULT, timeStyle = DateFormat.DEFAULT, locale?: Locale | null): SimpleDateFormat {
        return new SimpleDateFormat(DATE_PATTERNS[style(dateStyle)] + ' ' + TIME_PATTERNS[style(timeStyle)], locale);
    }
}

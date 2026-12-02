import { Calendar } from './Calendar';
import type { TimeZone } from './TimeZone';

// java.util.GregorianCalendar
export class GregorianCalendar extends Calendar {
    // java.util.GregorianCalendar.<init>()V
    // java.util.GregorianCalendar.<init>(Ljava/util/TimeZone;)V
    constructor(zone?: TimeZone | null) {
        super(zone);
    }
}

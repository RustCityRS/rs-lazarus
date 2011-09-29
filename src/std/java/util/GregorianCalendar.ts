// Copied by rs-lazarus from its std/src/java/util/GregorianCalendar.ts into the RuneScape 2 (rev
// 667) client (built 2011-09-29), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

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

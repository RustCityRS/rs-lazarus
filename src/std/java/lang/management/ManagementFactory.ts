// Copied by rs-lazarus from its std/src/java/lang/management/ManagementFactory.ts into the Old
// School RuneScape (rev 171) client (built 2018-05-21), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { ArrayList } from '../../util/ArrayList';

// java.lang.management.ManagementFactory
export class ManagementFactory {
    // java.lang.management.ManagementFactory.getGarbageCollectorMXBeans()Ljava/util/List;
    static getGarbageCollectorMXBeans(): ArrayList {
        // Browsers expose no JVM garbage collector beans.
        return new ArrayList(0);
    }
}

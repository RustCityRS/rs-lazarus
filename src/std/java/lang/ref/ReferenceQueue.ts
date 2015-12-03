// Copied by rs-lazarus from its std/src/java/lang/ref/ReferenceQueue.ts into the Old School
// RuneScape (rev 102) client (built 2015-12-03), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Reference } from './Reference';

// java.lang.ref.ReferenceQueue
export class ReferenceQueue {
    // java.lang.ref.ReferenceQueue.poll()Ljava/lang/ref/Reference;
    poll(): Reference | null {
        return null;
    }

    // java.lang.ref.ReferenceQueue.remove(J)Ljava/lang/ref/Reference;
    remove(_timeout?: bigint): Reference | null {
        return null;
    }
}

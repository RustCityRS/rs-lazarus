// Copied by rs-lazarus from its std/src/java/util/concurrent/ConcurrentMap.ts into the Old School
// RuneScape (rev 220) client (built 2024-02-01), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Map } from '../Map';

// java.util.concurrent.ConcurrentMap
export interface ConcurrentMap<K = unknown, V = unknown> extends Map<K, V> {
    // java.util.concurrent.ConcurrentMap.putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    putIfAbsent(key: K | null, value: V | null): V | null;
}

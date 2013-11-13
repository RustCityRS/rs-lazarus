// Copied by rs-lazarus from its std/src/java/lang/management/GarbageCollectorMXBean.ts into the
// RuneScape 3 (rev 785) client (built 2013-11-13), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.lang.management.GarbageCollectorMXBean
export interface GarbageCollectorMXBean {
    // java.lang.management.GarbageCollectorMXBean.getCollectionTime()J
    getCollectionTime(): bigint;
    // java.lang.management.MemoryManagerMXBean.isValid()Z
    isValid(): boolean;
}

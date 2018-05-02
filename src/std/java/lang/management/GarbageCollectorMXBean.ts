// Copied by rs-lazarus from its std/src/java/lang/management/GarbageCollectorMXBean.ts into the Old
// School RuneScape (rev 170) client (built 2018-05-02), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.lang.management.GarbageCollectorMXBean
export interface GarbageCollectorMXBean {
    // java.lang.management.GarbageCollectorMXBean.getCollectionTime()J
    getCollectionTime(): bigint;
    // java.lang.management.MemoryManagerMXBean.isValid()Z
    isValid(): boolean;
}

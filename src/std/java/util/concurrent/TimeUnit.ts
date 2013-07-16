// Copied by rs-lazarus from its std/src/java/util/concurrent/TimeUnit.ts into the RuneScape 2 (rev
// 772) client (built 2013-07-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.concurrent.TimeUnit
export class TimeUnit {
    // java.util.concurrent.TimeUnit.MILLISECONDS:Ljava/util/concurrent/TimeUnit;
    static readonly MILLISECONDS = new TimeUnit();

    // java.util.concurrent.TimeUnit.toMillis(J)J
    toMillis(duration: bigint): bigint {
        return duration;
    }
}

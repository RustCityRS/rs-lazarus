// Copied by rs-lazarus from its std/src/java/util/Enumeration.ts into the RuneScape Classic (rev
// 178) client (built 2003-11-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.Enumeration
export interface Enumeration<T = unknown> {
    // java.util.Enumeration.hasMoreElements()Z
    hasMoreElements(): boolean;
    // java.util.Enumeration.nextElement()Ljava/lang/Object;
    nextElement(): T | null;
}

// Copied by rs-lazarus from its std/src/java/util/Enumeration.ts into the Old School RuneScape (rev
// 205) client (built 2022-04-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.Enumeration
export interface Enumeration<T = unknown> {
    // java.util.Enumeration.hasMoreElements()Z
    hasMoreElements(): boolean;
    // java.util.Enumeration.nextElement()Ljava/lang/Object;
    nextElement(): T | null;
}

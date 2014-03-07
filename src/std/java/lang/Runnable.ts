// Copied by rs-lazarus from its std/src/java/lang/Runnable.ts into the RuneScape 3 (rev 799) client
// (built 2014-03-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.lang.Runnable
export interface Runnable {
    // java.lang.Runnable.run()V
    run(): void | Promise<void>;
}

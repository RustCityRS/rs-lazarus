// Copied by rs-lazarus from its std/src/java/util/concurrent/Callable.ts into the Old School
// RuneScape (rev 180) client (built 2019-04-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.util.concurrent.Callable
export interface Callable<T = unknown> {
    // java.util.concurrent.Callable.call()Ljava/lang/Object;
    call(): T | Promise<T>;
}

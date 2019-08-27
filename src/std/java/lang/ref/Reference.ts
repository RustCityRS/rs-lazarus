// Copied by rs-lazarus from its std/src/java/lang/ref/Reference.ts into the Old School RuneScape
// (rev 183) client (built 2019-08-27), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus


// java.lang.ref.Reference
export abstract class Reference {
    // java.lang.ref.Reference.get()Ljava/lang/Object;
    abstract get(): unknown;
    // java.lang.ref.Reference.clear()V
    abstract clear(): void;

    // java.lang.ref.Reference.enqueue()Z
    enqueue(): boolean {
        return false;
    }

    // java.lang.ref.Reference.isEnqueued()Z
    isEnqueued(): boolean {
        return false;
    }
}

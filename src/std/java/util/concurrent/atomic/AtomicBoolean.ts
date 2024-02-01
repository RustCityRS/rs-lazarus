// Copied by rs-lazarus from its std/src/java/util/concurrent/atomic/AtomicBoolean.ts into the Old
// School RuneScape (rev 220) client (built 2024-02-01), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.util.concurrent.atomic.AtomicBoolean
export class AtomicBoolean {
    // java.util.concurrent.atomic.AtomicBoolean.<init>()V
    // java.util.concurrent.atomic.AtomicBoolean.<init>(Z)V
    constructor(private value = false) {
    }

    // java.util.concurrent.atomic.AtomicBoolean.get()Z
    get(): boolean {
        return this.value;
    }

    // java.util.concurrent.atomic.AtomicBoolean.set(Z)V
    set(value: boolean): void {
        this.value = value;
    }
}

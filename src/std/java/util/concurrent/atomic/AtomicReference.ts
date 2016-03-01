// Copied by rs-lazarus from its std/src/java/util/concurrent/atomic/AtomicReference.ts into the
// RuneScape 3 (rev 866) client (built 2016-03-01), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.util.concurrent.atomic.AtomicReference
export class AtomicReference<T = unknown> {
    // java.util.concurrent.atomic.AtomicReference.<init>()V
    // java.util.concurrent.atomic.AtomicReference.<init>(Ljava/lang/Object;)V
    constructor(private value: T | null = null) {
    }

    // java.util.concurrent.atomic.AtomicReference.get()Ljava/lang/Object;
    get(): T | null {
        return this.value;
    }

    // java.util.concurrent.atomic.AtomicReference.set(Ljava/lang/Object;)V
    set(value: T | null): void {
        this.value = value;
    }
}

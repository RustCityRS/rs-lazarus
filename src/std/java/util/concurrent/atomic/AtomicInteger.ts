// Copied by rs-lazarus from its std/src/java/util/concurrent/atomic/AtomicInteger.ts into the Old
// School RuneScape (rev 218) client (built 2023-10-20), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.util.concurrent.atomic.AtomicInteger
export class AtomicInteger {
    // java.util.concurrent.atomic.AtomicInteger.<init>()V
    // java.util.concurrent.atomic.AtomicInteger.<init>(I)V
    constructor(private value = 0) {
    }

    // java.util.concurrent.atomic.AtomicInteger.getAndIncrement()I
    getAndIncrement(): number {
        const old = this.value;
        this.value = (old + 1) | 0;
        return old;
    }
}

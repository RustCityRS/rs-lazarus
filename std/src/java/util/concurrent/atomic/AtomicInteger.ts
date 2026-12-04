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

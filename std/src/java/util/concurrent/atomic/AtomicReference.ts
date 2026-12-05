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

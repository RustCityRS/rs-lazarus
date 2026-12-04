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

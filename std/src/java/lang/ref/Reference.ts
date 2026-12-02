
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

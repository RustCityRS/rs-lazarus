// java.util.Iterator
export interface Iterator<T = unknown> {
    // java.util.Iterator.hasNext()Z
    hasNext(): boolean;
    // java.util.Iterator.next()Ljava/lang/Object;
    next(): T | null;
    // java.util.Iterator.remove()V
    remove(): void;
}

import type { Iterator } from './Iterator';

// java.util.ListIterator
export interface ListIterator<T = unknown> extends Iterator<T> {
    // java.util.ListIterator.previous()Ljava/lang/Object;
    previous(): T | null;
    // java.util.ListIterator.add(Ljava/lang/Object;)V
    add(value: T | null): void;
}

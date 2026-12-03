import type { Collection } from './Collection';

// java.util.Queue
export interface Queue<T = unknown> extends Collection<T> {
    offer(value: T | null): boolean;
    peek(): T | null;
    // java.util.Collection.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Queue.poll()Ljava/lang/Object;
    poll(): T | null;
}

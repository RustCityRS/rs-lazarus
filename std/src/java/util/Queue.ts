import type { Collection } from './Collection';

// java.util.Queue
export interface Queue<T = unknown> extends Collection<T> {
    // java.util.Queue.offer(Ljava/lang/Object;)Z
    offer(value: T | null): boolean;
    // java.util.Queue.peek()Ljava/lang/Object;
    peek(): T | null;
    // java.util.Collection.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Queue.poll()Ljava/lang/Object;
    poll(): T | null;
}

import type { Collection } from './Collection';
import type { Iterator } from './Iterator';

// java.util.Set
export interface Set<T = unknown> extends Collection<T> {
    // java.util.Set.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T>;
    contains(value: unknown): boolean;
    remove(value: unknown): boolean;
    clear(): void;
    isEmpty(): boolean;
    toArray(): Array<T | null>;
}

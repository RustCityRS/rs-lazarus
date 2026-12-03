import type { Iterable } from '../lang/Iterable';

// java.util.Collection
export interface Collection<T = unknown> extends Iterable<T> {
    // java.util.Collection.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean;
    // java.util.Collection.addAll(Ljava/util/Collection;)Z
    addAll(c: Collection<T> | null): boolean;
    // java.util.Collection.size()I
    size(): number;
    // java.util.Collection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null> | null;
}

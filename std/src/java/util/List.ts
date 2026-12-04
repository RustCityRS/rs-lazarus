import type { Collection } from './Collection';
import type { ListIterator } from './ListIterator';
import type { Iterator } from './Iterator';

// java.util.List
export interface List<T = unknown> extends Collection<T> {
    // java.util.List.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null>;
    // java.util.List.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T>;
    // java.util.List.listIterator()Ljava/util/ListIterator;
    listIterator(): ListIterator<T>;
    // java.util.List.get(I)Ljava/lang/Object;
    get(index: number): T | null;
}

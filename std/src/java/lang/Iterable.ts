import type { Iterator } from '../util/Iterator';

// java.lang.Iterable
export interface Iterable<T = unknown> {
    // java.lang.Iterable.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T> | null | Promise<Iterator<T> | null>;
}

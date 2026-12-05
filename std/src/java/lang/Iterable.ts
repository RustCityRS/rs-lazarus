import type { Iterator, MaybeAsyncIterator } from '../util/Iterator';

// java.lang.Iterable
export interface Iterable<T = unknown, Cursor extends MaybeAsyncIterator<T> = Iterator<T>> {
    // java.lang.Iterable.iterator()Ljava/util/Iterator;
    iterator(): Cursor | null;
}

// java.lang.Iterable when constructing a translated cursor can suspend.
export interface MaybeAsyncIterable<T = unknown, Cursor extends MaybeAsyncIterator<T> = Iterator<T>> {
    // java.lang.Iterable.iterator()Ljava/util/Iterator;
    iterator(): Cursor | null | Promise<Cursor | null>;
}

// java.lang.Iterable with a synchronous factory and a potentially suspending Iterator.next.
export type IterableWithAsyncNext<T = unknown> = Iterable<T, MaybeAsyncIterator<T>>;

// java.lang.Iterable when both the factory and Iterator.next can suspend.
export type MaybeAsyncIterableWithAsyncNext<T = unknown> = MaybeAsyncIterable<T, MaybeAsyncIterator<T>>;

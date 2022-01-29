// Copied by rs-lazarus from its std/src/java/util/Iterator.ts into the Old School RuneScape (rev
// 203) client (built 2022-01-29), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.Iterator
export interface Iterator<T = unknown> {
    // java.util.Iterator.hasNext()Z
    hasNext(): boolean;
    // java.util.Iterator.next()Ljava/lang/Object;
    next(): T | null;
    // java.util.Iterator.remove()V
    remove(): void;
}

// java.util.Iterator when advancing a translated cursor can suspend.
export interface MaybeAsyncIterator<T = unknown> extends Omit<Iterator<T>, 'next'> {
    // java.util.Iterator.next()Ljava/lang/Object;
    next(): T | null | Promise<T | null>;
}

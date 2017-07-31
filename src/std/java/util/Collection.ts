// Copied by rs-lazarus from its std/src/java/util/Collection.ts into the Old School RuneScape (rev
// 151) client (built 2017-07-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Iterator } from './Iterator';
import type { Iterable } from '../lang/Iterable';

// java.util.Collection
export interface Collection<T = unknown> extends Iterable<T> {
    // java.util.Collection.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T> | null;

    // java.util.Collection.clear()V
    clear(): void;
    // java.util.Collection.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean;
    // java.util.Collection.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean;
    // java.util.Collection.addAll(Ljava/util/Collection;)Z
    addAll(c: Collection<T> | null): boolean;
    // java.util.Collection.size()I
    size(): number;
    // java.util.Collection.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Collection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null> | null;
}

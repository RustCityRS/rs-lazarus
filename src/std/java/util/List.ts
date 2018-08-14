// Copied by rs-lazarus from its std/src/java/util/List.ts into the Old School RuneScape (rev 173)
// client (built 2018-08-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import type { ListIterator } from './ListIterator';
import type { Iterator } from './Iterator';

// java.util.List
export interface List<T = unknown> extends Collection<T> {
    // java.util.List.clear()V
    clear(): void;

    // java.util.List.set(ILjava/lang/Object;)Ljava/lang/Object;
    set(index: number, value: T | null): T | null;

    // java.util.List.add(ILjava/lang/Object;)V
    addAt(index: number, value: T | null): void;

    // java.util.List.remove(I)Ljava/lang/Object;
    removeAt(index: number): T | null;

    // java.util.List.remove(Ljava/lang/Object;)Z
    removeValue(value: unknown): boolean;

    // java.util.List.retainAll(Ljava/util/Collection;)Z
    retainAll(collection: Collection<unknown> | null): boolean;

    // java.util.List.isEmpty()Z
    isEmpty(): boolean;

    // java.util.List.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean;

    // java.util.List.indexOf(Ljava/lang/Object;)I
    indexOf(value: unknown): number;

    // java.util.List.subList(II)Ljava/util/List;
    subList(from: number, to: number): List<T>;

    // java.util.List.toArray([Ljava/lang/Object;)[Ljava/lang/Object;
    toArray(dest: unknown[] | null): unknown[];

    // java.util.List.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null>;
    // java.util.List.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T>;
    // java.util.List.listIterator()Ljava/util/ListIterator;
    listIterator(): ListIterator<T>;
    // java.util.List.get(I)Ljava/lang/Object;
    get(index: number): T | null;
}

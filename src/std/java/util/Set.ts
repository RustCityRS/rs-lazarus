// Copied by rs-lazarus from its std/src/java/util/Set.ts into the Old School RuneScape (rev 191)
// client (built 2020-07-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import type { Iterator } from './Iterator';

// java.util.Set
export interface Set<T = unknown> extends Collection<T> {
    // java.util.Set.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T>;
    // java.util.Set.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean;
    // java.util.Set.remove(Ljava/lang/Object;)Z
    remove(value: unknown): boolean;
    // java.util.Set.clear()V
    clear(): void;
    // java.util.Set.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Set.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null>;
}

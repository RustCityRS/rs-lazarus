// Copied by rs-lazarus from its std/src/java/util/AbstractCollection.ts into the Old School
// RuneScape (rev 213) client (built 2023-04-13), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import type { Iterator } from './Iterator';

// java.util.AbstractCollection
export abstract class AbstractCollection<T = unknown> implements Collection<T> {
    // java.util.AbstractCollection.iterator()Ljava/util/Iterator;
    abstract iterator(): Iterator<T> | null;
    // java.util.AbstractCollection.size()I
    abstract size(): number;
    // java.util.AbstractCollection.clear()V
    abstract clear(): void;
    // java.util.AbstractCollection.contains(Ljava/lang/Object;)Z
    abstract contains(value: unknown): boolean;
    // java.util.AbstractCollection.add(Ljava/lang/Object;)Z
    abstract add(value: T | null): boolean;
    // java.util.AbstractCollection.addAll(Ljava/util/Collection;)Z
    abstract addAll(c: Collection<T> | null): boolean;
    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    abstract toArray(): Array<T | null> | null;

    // java.util.AbstractCollection.isEmpty()Z
    isEmpty(): boolean {
        return this.size() === 0;
    }
}

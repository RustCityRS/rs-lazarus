// Copied by rs-lazarus from its std/src/java/util/HashSet.ts into the Old School RuneScape (rev
// 195) client (built 2021-03-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import type { Collection } from './Collection';
import { HashMap } from './HashMap';
import type { Iterator } from './Iterator';
import type { Set } from './Set';

// java.util.HashSet
export class HashSet<T = unknown> implements Set<T> {
    private readonly map: HashMap<T, boolean>;

    // java.util.HashSet.<init>()V
    // java.util.HashSet.<init>(I)V
    constructor(capacity = 16) {
        this.map = new HashMap(capacity);
    }

    // java.util.HashSet.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean {
        return this.map.put(value, true) === null;
    }

    // java.util.AbstractCollection.addAll(Ljava/util/Collection;)Z
    addAll(source: Collection<T> | null): boolean {
        const it = requireNonNull(requireNonNull(source).iterator());
        let changed = false;
        while (it.hasNext()) {
            if (this.add(it.next())) {
                changed = true;
            }
        }
        return changed;
    }

    // java.util.HashSet.clear()V
    clear(): void {
        this.map.clear();
    }
    // java.util.HashSet.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean {
        return this.map.containsKey(value);
    }
    // java.util.HashSet.remove(Ljava/lang/Object;)Z
    remove(value: unknown): boolean {
        return this.map.remove(value) !== null;
    }
    // java.util.HashSet.size()I
    size(): number {
        return this.map.size();
    }
    // java.util.HashSet.isEmpty()Z
    isEmpty(): boolean {
        return this.map.size() === 0;
    }
    // java.util.HashSet.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T> {
        return this.map.keySet().iterator();
    }
    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null> {
        return this.map.keySet().toArray();
    }
}

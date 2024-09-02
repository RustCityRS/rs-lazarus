// Copied by rs-lazarus from its std/src/java/util/TreeSet.ts into the Old School RuneScape (rev
// 225) client (built 2024-09-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { compare } from './ordering';
import type { Set } from './Set';
import type { Collection } from './Collection';
import type { Iterator } from './Iterator';
import { ArrayList } from './ArrayList';
import { NullPointerException } from '../lang/NullPointerException';

// java.util.TreeSet
export class TreeSet<T = unknown> implements Set<T> {
    private readonly values = new ArrayList<T>();

    // java.util.TreeSet.<init>()V
    // java.util.TreeSet.<init>(Ljava/util/Collection;)V
    constructor(source?: Collection<T> | null) {
        if (source !== undefined) {
            this.addAll(source);
        }
    }

    // java.util.TreeSet.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean {
        if (value === null) {
            throw new NullPointerException();
        }
        const pos = this.find(value);
        if (pos >= 0) {
            return false;
        }
        this.values.addAt(~pos, value);
        return true;
    }

    // java.util.TreeSet.addAll(Ljava/util/Collection;)Z
    addAll(source: Collection<T> | null): boolean {
        if (source === null) {
            throw new NullPointerException();
        }
        const it = source.iterator()!;
        let changed = false;
        while (it.hasNext()) {
            if (this.add(it.next())) {
                changed = true;
            }
        }
        return changed;
    }

    // java.util.TreeSet.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean {
        return this.find(value) >= 0;
    }

    // java.util.TreeSet.remove(Ljava/lang/Object;)Z
    remove(value: unknown): boolean {
        const i = this.find(value);
        if (i < 0) {
            return false;
        }
        this.values.removeAt(i);
        return true;
    }

    // java.util.TreeSet.size()I
    size(): number {
        return this.values.size();
    }

    // java.util.TreeSet.isEmpty()Z
    isEmpty(): boolean {
        return this.values.isEmpty();
    }

    // java.util.TreeSet.clear()V
    clear(): void {
        this.values.clear();
    }

    // java.util.TreeSet.iterator()Ljava/util/Iterator;
    iterator(): Iterator<T> {
        return this.values.iterator();
    }

    // java.util.TreeSet.toArray()[Ljava/lang/Object;
    toArray(): (T | null)[] {
        return this.values.toArray();
    }

    // Finds the sorted insertion position using the java.util.TreeSet comparator.
    private find(value: unknown): number {
        if (value == null) {
            throw new NullPointerException();
        }
        let lo = 0, hi = this.values.size();
        while (lo < hi) {
            const mid = (lo + hi) >>> 1, cmp = compare<unknown>(value, this.values.get(mid));
            if (!cmp) {
                return mid;
            }
            if (cmp < 0) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        return ~lo;
    }
}

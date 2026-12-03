import { requireNonNull } from '../../jvm';
import type { Collection } from './Collection';
import { HashMap } from './HashMap';
import type { Iterator } from './Iterator';
import type { Set } from './Set';

// java.util.HashSet
export class HashSet<T = unknown> implements Set<T> {
    private readonly map: HashMap<T, boolean>;

    constructor(capacity = 16) {
        this.map = new HashMap(capacity);
    }

    add(value: T | null): boolean {
        return this.map.put(value, true) === null;
    }

    addAll(source: Collection<T> | null): boolean {
        const it = requireNonNull(requireNonNull(source).iterator());
        let changed = false;
        while (it.hasNext()) {
            if (this.add(it.next())) changed = true;
        }
        return changed;
    }

    clear(): void { this.map.clear(); }
    contains(value: unknown): boolean { return this.map.containsKey(value); }
    remove(value: unknown): boolean { return this.map.remove(value) !== null; }
    size(): number { return this.map.size(); }
    isEmpty(): boolean { return this.map.size() === 0; }
    iterator(): Iterator<T> { return this.map.keySet().iterator(); }
    toArray(): Array<T | null> { return this.map.keySet().toArray(); }
}

import { ObjectOps, requireNonNull } from '../../jvm';
import { IllegalStateException } from '../lang/IllegalStateException';
import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';
import type { Collection } from './Collection';
import { ConcurrentModificationException } from './ConcurrentModificationException';
import type { Map } from './Map';
import type { Map_Entry } from './Map_Entry';
import { NoSuchElementException } from './NoSuchElementException';
import type { Set } from './Set';

// Mutable java.util.Map$Entry used by java.util.HashMap and java.util.Hashtable.
export class Entry<K, V> implements Map_Entry<K, V> {
    // Stores the key and value backing a java.util.Map$Entry.
    constructor(readonly key: K | null, public value: V | null) {
    }

    // java.util.Map$Entry.getKey()Ljava/lang/Object;
    getKey(): K | null {
        return this.key;
    }

    // java.util.Map$Entry.getValue()Ljava/lang/Object;
    getValue(): V | null {
        return this.value;
    }

    // java.util.Map$Entry.setValue(Ljava/lang/Object;)Ljava/lang/Object;
    setValue(value: V | null): V | null {
        const previous = this.value;
        this.value = value;
        return previous;
    }

    // java.util.Map$Entry.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        if (other === this) {
            return true;
        }
        if (typeof other !== 'object' || other === null || !('getKey' in other) || !('getValue' in other)) {
            return false;
        }
        if (typeof other.getKey !== 'function' || typeof other.getValue !== 'function') {
            return false;
        }
        const key = other.getKey();
        const value = other.getValue();
        return (this.key === key || (this.key != null && ObjectOps.equals(this.key, key))) &&
            (this.value === value || (this.value != null && ObjectOps.equals(this.value, value)));
    }

    // java.util.Map$Entry.hashCode()I
    hashCode(): number {
        return (this.key == null ? 0 : ObjectOps.hashCode(this.key)) ^
            (this.value == null ? 0 : ObjectOps.hashCode(this.value));
    }
}

// All three Java map views are live. Their iterators remove from the map and share its version.
// Shared implementation of java.util.Map.keySet(), values(), and entrySet().
export function mapView<K, V, T>(
    map: Map<K, V>,
    entries: () => Entry<K, V>[],
    version: () => number,
    select: (entry: Entry<K, V>) => T | null,
): Set<T> {
    function find(value: unknown) {
        return entries().find(entry => {
            const item = select(entry);
            return item === value || (value != null && ObjectOps.equals(value, item));
        });
    }
    // Live java.util.Collection view (java.util.Set for keys and entries).
    return {
        // java.util.Collection.size()I
        size: () => map.size(),
        // java.util.Collection.isEmpty()Z
        isEmpty: () => map.size() === 0,
        // java.util.Collection.clear()V
        clear: () => map.clear(),
        // java.util.Collection.contains(Ljava/lang/Object;)Z
        contains: value => find(value) !== undefined,
        // java.util.Collection.remove(Ljava/lang/Object;)Z
        remove: value => {
            const entry = find(value);
            if (!entry) return false;
            map.remove(entry.key);
            return true;
        },
        // java.util.Collection.add(Ljava/lang/Object;)Z
        add: () => {
            throw new UnsupportedOperationException();
        },
        // java.util.Collection.addAll(Ljava/util/Collection;)Z
        addAll: (source: Collection<T> | null) => {
            if (requireNonNull(requireNonNull(source).iterator()).hasNext()) throw new UnsupportedOperationException();
            return false;
        },
        // java.util.Collection.toArray()[Ljava/lang/Object;
        toArray: () => entries().map(select),
        // java.util.Collection.iterator()Ljava/util/Iterator;
        iterator: () => {
            const snapshot = entries();
            let index = 0;
            let last: Entry<K, V> | undefined;
            let expected = version();
            const check = () => {
                if (expected !== version()) throw new ConcurrentModificationException();
            };
            // java.util.Iterator over this map view.
            return {
                // java.util.Iterator.hasNext()Z
                hasNext: () => index < snapshot.length,
                // java.util.Iterator.next()Ljava/lang/Object;
                next: () => {
                    check();
                    if (index >= snapshot.length) throw new NoSuchElementException();
                    last = snapshot[index++];
                    return select(last);
                },
                // java.util.Iterator.remove()V
                remove: () => {
                    check();
                    if (!last) throw new IllegalStateException();
                    map.remove(last.key);
                    last = undefined;
                    expected = version();
                },
            };
        },
    };
}

// java.util.Map.putAll(Ljava/util/Map;)V
export function putAll<K, V>(target: Map<K, V>, source: Map<K, V> | null): void {
    const it = requireNonNull(source).entrySet().iterator();
    while (it.hasNext()) {
        const entry = requireNonNull(it.next());
        target.put(entry.getKey(), entry.getValue());
    }
}

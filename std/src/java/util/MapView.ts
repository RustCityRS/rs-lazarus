import { ObjectOps, requireNonNull } from '../../jvm';
import { IllegalStateException } from '../lang/IllegalStateException';
import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';
import type { Collection } from './Collection';
import { ConcurrentModificationException } from './ConcurrentModificationException';
import type { Map } from './Map';
import type { Map_Entry } from './Map_Entry';
import { NoSuchElementException } from './NoSuchElementException';
import type { Set } from './Set';

export class Entry<K, V> implements Map_Entry<K, V> {
    constructor(readonly key: K | null, public value: V | null) {}

    getKey(): K | null {
        return this.key;
    }

    getValue(): V | null {
        return this.value;
    }

    setValue(value: V | null): V | null {
        const previous = this.value;
        this.value = value;
        return previous;
    }

    equals(other: unknown): boolean {
        if (other === this) return true;
        if (typeof other !== 'object' || other === null || !('getKey' in other) || !('getValue' in other)) return false;
        if (typeof other.getKey !== 'function' || typeof other.getValue !== 'function') return false;
        const key = other.getKey();
        const value = other.getValue();
        return (this.key === key || (this.key != null && ObjectOps.equals(this.key, key))) &&
            (this.value === value || (this.value != null && ObjectOps.equals(this.value, value)));
    }

    hashCode(): number {
        return (this.key == null ? 0 : ObjectOps.hashCode(this.key)) ^
            (this.value == null ? 0 : ObjectOps.hashCode(this.value));
    }
}

// All three Java map views are live. Their iterators remove from the map and share its version.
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
    return {
        size: () => map.size(),
        isEmpty: () => map.size() === 0,
        clear: () => map.clear(),
        contains: value => find(value) !== undefined,
        remove: value => {
            const entry = find(value);
            if (!entry) return false;
            map.remove(entry.key);
            return true;
        },
        add: () => {
            throw new UnsupportedOperationException();
        },
        addAll: (source: Collection<T> | null) => {
            if (requireNonNull(requireNonNull(source).iterator()).hasNext()) throw new UnsupportedOperationException();
            return false;
        },
        toArray: () => entries().map(select),
        iterator: () => {
            const snapshot = entries();
            let index = 0;
            let last: Entry<K, V> | undefined;
            let expected = version();
            const check = () => {
                if (expected !== version()) throw new ConcurrentModificationException();
            };
            return {
                hasNext: () => index < snapshot.length,
                next: () => {
                    check();
                    if (index >= snapshot.length) throw new NoSuchElementException();
                    last = snapshot[index++];
                    return select(last);
                },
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

export function putAll<K, V>(target: Map<K, V>, source: Map<K, V> | null): void {
    const it = requireNonNull(source).entrySet().iterator();
    while (it.hasNext()) {
        const entry = requireNonNull(it.next());
        target.put(entry.getKey(), entry.getValue());
    }
}

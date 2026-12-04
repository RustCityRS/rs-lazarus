import { NullPointerException } from '../lang/NullPointerException';
import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';
import { AbstractList } from './AbstractList';
import type { Collection } from './Collection';
import type { Comparator } from './Comparator';
import type { Iterator } from './Iterator';
import type { List } from './List';
import type { Map } from './Map';
import type { Map_Entry } from './Map_Entry';
import type { Set } from './Set';
import { compare } from './ordering';

function immutable(): never {
    throw new UnsupportedOperationException();
}

// java.util.Collections$EmptyList
class EmptyList extends AbstractList<never> {
    // java.util.AbstractList.add(Ljava/lang/Object;)Z
    override add(): never {
        return immutable();
    }

    // java.util.AbstractList.add(ILjava/lang/Object;)V
    override addAt(): never {
        return immutable();
    }
}

const empty = new EmptyList();

// java.util.Collections$UnmodifiableCollection
function readOnly<T, U>(source: Collection<T>, wrap: (item: T | null) => U | null): Collection<U> {
    return {
        clear: immutable,
        size: () => source.size(),
        contains: value => source.contains(value),
        add: immutable,
        addAll: immutable,
        toArray: () => source.toArray()!.map(wrap),
        iterator: () => {
            const it = source.iterator()!;
            return {
                hasNext: () => it.hasNext(),
                next: () => wrap(it.next()),
                remove: immutable
            };
        },
    };
}

// java.util.Collections$UnmodifiableSet
function readOnlySet<T, U>(source: Set<T>, wrap: (item: T | null) => U | null): Set<U> {
    const view = readOnly(source, wrap);
    return {
        ...view,
        isEmpty: () => source.isEmpty(),
        clear: immutable,
        remove: immutable,
        toArray: () => view.toArray()!,
        iterator: () => view.iterator()!
    };
}

// java.util.Collections
export class Collections {
    // java.util.Collections.emptyList()Ljava/util/List;
    static emptyList<T>(): List<T> {
        return empty;
    }

    // java.util.Collections.reverseOrder(Ljava/util/Comparator;)Ljava/util/Comparator;
    static reverseOrder(comparator: Comparator | null = null): Comparator {
        return { compare: (a, b) => compare(b, a, comparator) };
    }

    // java.util.Collections.sort(Ljava/util/List;)V
    // java.util.Collections.sort(Ljava/util/List;Ljava/util/Comparator;)V
    static sort<T>(list: List<T> | null, comparator: Comparator | null = null): void {
        if (!list) {
            throw new NullPointerException();
        }
        const sorted = list.toArray().sort((a, b) => compare(a, b, comparator));
        for (let i = 0; i < sorted.length; i++) {
            list.set(i, sorted[i]);
        }
    }

    // java.util.Collections.unmodifiableSet(Ljava/util/Set;)Ljava/util/Set;
    static unmodifiableSet<T>(source: Set<T> | null): Set<T> {
        if (!source) {
            throw new NullPointerException();
        }
        return readOnlySet(source, x => x);
    }

    // java.util.Collections.unmodifiableMap(Ljava/util/Map;)Ljava/util/Map;
    static unmodifiableMap<K, V>(source: Map<K, V> | null): Map<K, V> {
        if (!source) {
            throw new NullPointerException();
        }
        return {
            size: () => source.size(),
            isEmpty: () => source.isEmpty(),
            get: key => source.get(key),
            containsKey: key => source.containsKey(key),
            clear: immutable,
            put: immutable,
            putAll: immutable,
            remove: immutable,
            keySet: () => this.unmodifiableSet(source.keySet()),
            values: () => readOnly(source.values(), x => x),
            entrySet: () => readOnlySet(source.entrySet(), entry => entry && ({
                getKey: () => entry.getKey(),
                getValue: () => entry.getValue(),
                setValue: immutable,
            })),
        };
    }
}

// Copied by rs-lazarus from its std/src/java/util/Collections.ts into the Old School RuneScape (rev
// 121) client (built 2016-08-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ObjectOps, markInterfaces } from '../../jvm';
import { NullPointerException } from '../lang/NullPointerException';
import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';
import { AbstractList } from './AbstractList';
import type { Collection } from './Collection';
import type { Comparator } from './Comparator';
import type { Iterator } from './Iterator';
import type { List } from './List';
import type { Map } from './Map';
import { Map_Entry, entryEquals } from './Map_Entry';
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

// java.util.Collections$EmptyList exposes List<T> for any T and has no iterator elements.
interface EmptyListResult<T> extends List<T> {
    // java.util.Collections$EmptyList.iterator()Ljava/util/Iterator;
    iterator(): Iterator<never>;
}

// java.util.Collections$UnmodifiableMap$UnmodifiableEntrySet$UnmodifiableEntry
class UnmodifiableEntry<K, V> implements Map_Entry<K, V> {
    // java.util.Collections$UnmodifiableMap$UnmodifiableEntrySet$UnmodifiableEntry.<init>(Ljava/util/Map$Entry;)V
    constructor(private readonly entry: Map_Entry<K, V>) {
    }

    // java.util.Map$Entry.getKey()Ljava/lang/Object;
    getKey(): K | null {
        return this.entry.getKey();
    }

    // java.util.Map$Entry.getValue()Ljava/lang/Object;
    getValue(): V | null {
        return this.entry.getValue();
    }

    // java.util.Map$Entry.setValue(Ljava/lang/Object;)Ljava/lang/Object;
    setValue(_value: V | null): never {
        return immutable();
    }

    // java.util.Map$Entry.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return entryEquals(this, other);
    }

    // java.util.Map$Entry.hashCode()I
    hashCode(): number {
        return ObjectOps.hashCode(this.entry);
    }
}

markInterfaces(UnmodifiableEntry, Map_Entry.interfaceName);

// java.util.Collections$UnmodifiableCollection
function readOnly<T, U>(source: Collection<T>, wrap: (item: T | null) => U | null): Collection<U> {
    return {
        clear: immutable,
        size: () => source.size(),
        isEmpty: () => source.isEmpty(),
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
    static emptyList<T>(): EmptyListResult<T> {
        return empty;
    }

    // java.util.Collections.reverseOrder()Ljava/util/Comparator;
    // java.util.Collections.reverseOrder(Ljava/util/Comparator;)Ljava/util/Comparator;
    static reverseOrder<T = unknown>(comparator: Comparator<T> | null = null): Comparator<T> {
        return { compare: (a, b) => compare(b, a, comparator) };
    }

    // java.util.Collections.sort(Ljava/util/List;)V
    // java.util.Collections.sort(Ljava/util/List;Ljava/util/Comparator;)V
    static sort<T>(list: List<T> | null, comparator: Comparator<T> | null = null): void {
        if (!list) {
            throw new NullPointerException();
        }
        const sorted = list.toArray().sort((a, b) => compare(a, b, comparator));
        for (let i = 0; i < sorted.length; i++) {
            list.set(i, sorted[i]);
        }
    }

    // java.util.Collections.unmodifiableList(Ljava/util/List;)Ljava/util/List;
    static unmodifiableList<T>(source: List<T> | null): List<T> {
        if (!source) {
            throw new NullPointerException();
        }
        return {
            size: () => source.size(),
            isEmpty: () => source.isEmpty(),
            contains: value => source.contains(value),
            indexOf: value => source.indexOf(value),
            get: index => source.get(index),
            toArray: source.toArray.bind(source),
            subList: (from, to) => Collections.unmodifiableList(source.subList(from, to)),
            iterator: () => {
                const it = source.iterator();
                return { hasNext: () => it.hasNext(), next: () => it.next(), remove: immutable };
            },
            listIterator: () => {
                const it = source.listIterator();
                return {
                    hasNext: () => it.hasNext(),
                    next: () => it.next(),
                    previous: () => it.previous(),
                    add: immutable,
                    remove: immutable,
                };
            },
            add: immutable,
            addAt: immutable,
            addAll: immutable,
            set: immutable,
            clear: immutable,
            removeAt: immutable,
            removeValue: immutable,
            retainAll: immutable,
        };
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
            entrySet: () => {
                const entries = source.entrySet();
                return {
                    ...readOnlySet(entries, entry => entry && new UnmodifiableEntry(entry)),
                    contains: entry => entry instanceof Map_Entry && entries.contains(new UnmodifiableEntry(entry)),
                };
            },
        };
    }
}

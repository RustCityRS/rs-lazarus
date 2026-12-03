
import type { Collection } from './Collection';
import type { Map as JavaMap } from './Map';
import type { Map_Entry } from './Map_Entry';
import { Entry, mapView, putAll } from './MapView';
import type { Set as JavaSet } from './Set';
import type { Enumeration } from './Enumeration';

// java.util.Hashtable
export class Hashtable<K = unknown, V = unknown> implements JavaMap<K, V> {
    private readonly map = new Map<unknown, Entry<K, V>>();
    private version = 0;

    // java.util.Hashtable.<init>()V
    // java.util.Hashtable.<init>(I)V
    constructor(_initialCapacity?: number) {}

    // java.util.Hashtable.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(key: unknown): V | null {
        return this.map.get(key)?.value ?? null;
    }

    // java.util.Hashtable.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    put(key: K | null, value: V | null): V | null {
        const entry = this.map.get(key);
        if (entry) return entry.setValue(value) ?? null;
        this.map.set(key, new Entry<K, V>(key, value));
        this.version++;
        return null;
    }

    // java.util.Hashtable.containsKey(Ljava/lang/Object;)Z
    containsKey(key: unknown): boolean {
        if (key === null || key === undefined) throw new TypeError('NullPointerException');
        return this.map.has(key);
    }

    // java.util.Hashtable.remove(Ljava/lang/Object;)Ljava/lang/Object;
    remove(key: unknown): V | null {
        const prev = this.get(key);
        if (this.map.delete(key)) this.version++;
        return prev;
    }

    // java.util.Hashtable.isEmpty()Z
    isEmpty(): boolean {
        return this.map.size === 0;
    }

    // java.util.Hashtable.keys()Ljava/util/Enumeration;
    keys(): Enumeration<K> {
        return this.enumerate(entry => entry.key);
    }

    elements(): Enumeration<V> {
        return this.enumerate(entry => entry.value);
    }

    size(): number { return this.map.size; }

    clear(): void {
        this.map.clear();
        this.version++;
    }

    private view<T>(select: (entry: Entry<K, V>) => T | null): JavaSet<T> {
        return mapView(this, () => [...this.map.values()], () => this.version, select);
    }

    entrySet(): JavaSet<Map_Entry<K, V>> {
        return this.view<Map_Entry<K, V>>(entry => entry);
    }

    keySet(): JavaSet<K> {
        return this.view<K>(entry => entry.key);
    }

    values(): Collection<V> {
        return this.view<V>(entry => entry.value);
    }

    putAll(source: JavaMap<K, V> | null): void {
        putAll(this, source);
    }

    private enumerate<T>(select: (entry: Entry<K, V>) => T | null): Enumeration<T> {
        const snapshot = [...this.map.values()].map(select);
        let i = 0;
        return {
            hasMoreElements: () => i < snapshot.length,
            nextElement: () => {
                if (i >= snapshot.length) throw new RangeError('NoSuchElementException: Hashtable Enumerator');
                return snapshot[i++];
            },
        };
    }
}

// Copied by rs-lazarus from its std/src/java/util/HashMap.ts into the Old School RuneScape (rev
// 103) client (built 2015-12-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ObjectOps } from '../../jvm';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import type { Collection } from './Collection';
import { Entry, mapView, putAll } from './MapView';
import type { Map as JavaMap } from './Map';
import type { Map_Entry } from './Map_Entry';
import type { Set as JavaSet } from './Set';

// java.util.HashMap
export class HashMap<K = unknown, V = unknown> implements JavaMap<K, V> {
    private readonly buckets = new Map<number, Entry<K, V>[]>();
    private count = 0;
    private version = 0;

    // java.util.HashMap.<init>()V
    // java.util.HashMap.<init>(I)V
    constructor(capacity = 16) {
        if (capacity < 0) {
            throw new IllegalArgumentException('Negative capacity');
        }
    }

    // java.util.HashMap.isEmpty()Z
    isEmpty(): boolean {
        return this.count === 0;
    }

    // Computes the Java hash of a HashMap key, including its null key.
    private hash(key: unknown): number {
        return key == null ? 0 : ObjectOps.hashCode(key);
    }

    // Finds the entry for a Java key using its hashCode and equals methods.
    protected entry(key: unknown): Entry<K, V> | undefined {
        return this.buckets.get(this.hash(key))?.find(e => e.key === key || (key != null && ObjectOps.equals(key, e.key)));
    }

    // java.util.HashMap.containsKey(Ljava/lang/Object;)Z
    containsKey(key: unknown): boolean {
        return this.entry(key) !== undefined;
    }

    // java.util.HashMap.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(key: unknown): V | null {
        return this.entry(key)?.value ?? null;
    }

    // java.util.HashMap.size()I
    size(): number {
        return this.count;
    }

    // java.util.HashMap.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    put(key: K | null, value: V | null): V | null {
        const existing = this.entry(key);
        if (existing) {
            const previous = existing.value;
            existing.value = value;
            return previous;
        }
        const hash = this.hash(key);
        const bucket = this.buckets.get(hash);
        const entry = new Entry<K, V>(key, value);
        if (bucket) {
            bucket.push(entry);
        } else {
            this.buckets.set(hash, [entry]);
        }
        this.afterInsertion(entry);
        this.count++;
        this.version++;
        return null;
    }

    // Insertion hook for java.util.LinkedHashMap traversal order.
    protected afterInsertion(_entry: Entry<K, V>): void {
    }

    // Removal hook for java.util.LinkedHashMap traversal order.
    protected afterRemoval(_entry: Entry<K, V>): void {
    }

    // java.util.HashMap.remove(Ljava/lang/Object;)Ljava/lang/Object;
    remove(key: unknown): V | null {
        const entry = this.entry(key);
        if (!entry) {
            return null;
        }
        const hash = this.hash(key);
        const bucket = this.buckets.get(hash)!;
        bucket.splice(bucket.indexOf(entry), 1);
        if (bucket.length === 0) {
            this.buckets.delete(hash);
        }
        this.afterRemoval(entry);
        this.count--;
        this.version++;
        return entry.value;
    }

    // java.util.HashMap.clear()V
    clear(): void {
        this.buckets.clear();
        this.count = 0;
        this.version++;
    }

    // Supplies the entries traversed by the java.util.HashMap collection views.
    protected orderedEntries(): Entry<K, V>[] {
        return [...this.buckets.values()].flat();
    }

    // Builds the backed java.util.HashMap key, value, or entry collection.
    private view<T>(select: (entry: Entry<K, V>) => T | null): JavaSet<T> {
        return mapView(this, () => this.orderedEntries(), () => this.version, select);
    }

    // java.util.HashMap.entrySet()Ljava/util/Set;
    entrySet(): JavaSet<Map_Entry<K, V>> {
        return this.view<Map_Entry<K, V>>(entry => entry);
    }

    // java.util.HashMap.keySet()Ljava/util/Set;
    keySet(): JavaSet<K> {
        return this.view<K>(entry => entry.key);
    }

    // java.util.HashMap.values()Ljava/util/Collection;
    values(): Collection<V> {
        return this.view<V>(entry => entry.value);
    }

    // java.util.HashMap.putAll(Ljava/util/Map;)V
    putAll(source: JavaMap<K, V> | null): void {
        putAll(this, source);
    }
}

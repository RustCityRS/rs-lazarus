// Copied by rs-lazarus from its std/src/java/util/Map.ts into the Old School RuneScape (rev 188)
// client (built 2020-01-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import type { Map_Entry } from './Map_Entry';
import type { Set } from './Set';

// java.util.Map
// Java declares the lookup keys of get, containsKey and remove as Object.
export interface Map<K = unknown, V = unknown> {
    // java.util.Map.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Map.clear()V
    clear(): void;
    // java.util.Map.containsKey(Ljava/lang/Object;)Z
    containsKey(key: unknown): boolean;
    // java.util.Map.entrySet()Ljava/util/Set;
    entrySet(): Set<Map_Entry<K, V>>;
    // java.util.Map.keySet()Ljava/util/Set;
    keySet(): Set<K>;
    // java.util.Map.values()Ljava/util/Collection;
    values(): Collection<V>;
    // java.util.Map.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(key: unknown): V | null;
    // java.util.Map.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    put(key: K | null, value: V | null): V | null;
    // java.util.Map.putAll(Ljava/util/Map;)V
    putAll(source: Map<K, V> | null): void;
    // java.util.Map.remove(Ljava/lang/Object;)Ljava/lang/Object;
    remove(key: unknown): V | null;
    // java.util.Map.size()I
    size(): number;
}

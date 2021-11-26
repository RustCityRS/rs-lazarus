// Copied by rs-lazarus from its std/src/java/util/LinkedHashMap.ts into the Old School RuneScape
// (rev 202) client (built 2021-11-26), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { Entry } from './MapView';
import { HashMap } from './HashMap';

// java.util.LinkedHashMap
export class LinkedHashMap<K = unknown, V = unknown> extends HashMap<K, V> {
    private readonly order = new Set<Entry<K, V>>();

    // Links a new java.util.LinkedHashMap entry into insertion order.
    protected override afterInsertion(entry: Entry<K, V>): void {
        this.order.add(entry);
    }

    // Unlinks the removed java.util.LinkedHashMap entry from insertion order.
    protected override afterRemoval(entry: Entry<K, V>): void {
        this.order.delete(entry);
    }

    // Iterates java.util.LinkedHashMap entries in insertion order.
    protected override orderedEntries(): Entry<K, V>[] {
        return Array.from(this.order);
    }

    // java.util.LinkedHashMap.clear()V
    override clear(): void {
        super.clear();
        this.order.clear();
    }
}

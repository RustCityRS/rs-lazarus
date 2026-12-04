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

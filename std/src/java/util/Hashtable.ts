
import type { Enumeration } from './Enumeration';

// java.util.Hashtable
export class Hashtable {
    private readonly map = new Map<unknown, unknown>();

    // java.util.Hashtable.<init>()V
    // java.util.Hashtable.<init>(I)V
    constructor(_initialCapacity?: number) {}

    // java.util.Hashtable.get(Ljava/lang/Object;)Ljava/lang/Object;
    get(key: unknown): unknown {
        return this.map.get(key) ?? null;
    }

    // java.util.Hashtable.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    put(key: unknown, value: unknown): unknown {
        const prev = this.map.get(key) ?? null;
        this.map.set(key, value);
        return prev;
    }

    // java.util.Hashtable.containsKey(Ljava/lang/Object;)Z
    containsKey(key: unknown): boolean {
        if (key === null || key === undefined) throw new TypeError('NullPointerException');
        return this.map.has(key);
    }

    // java.util.Hashtable.remove(Ljava/lang/Object;)Ljava/lang/Object;
    remove(key: unknown): unknown {
        const prev = this.map.get(key) ?? null;
        this.map.delete(key);
        return prev;
    }

    // java.util.Hashtable.isEmpty()Z
    isEmpty(): boolean {
        return this.map.size === 0;
    }

    // java.util.Hashtable.keys()Ljava/util/Enumeration;
    keys(): Enumeration {
        const snapshot = [...this.map.keys()];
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

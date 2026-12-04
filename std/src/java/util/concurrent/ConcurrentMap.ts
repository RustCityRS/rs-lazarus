import type { Map } from '../Map';

// java.util.concurrent.ConcurrentMap
export interface ConcurrentMap<K = unknown, V = unknown> extends Map<K, V> {
    // java.util.concurrent.ConcurrentMap.putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    putIfAbsent(key: K | null, value: V | null): V | null;
}

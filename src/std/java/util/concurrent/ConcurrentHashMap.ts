// Copied by rs-lazarus from its std/src/java/util/concurrent/ConcurrentHashMap.ts into the Old
// School RuneScape (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { HashMap } from '../HashMap';
import { NullPointerException } from '../../lang/NullPointerException';

// java.util.concurrent.ConcurrentHashMap
export class ConcurrentHashMap<K = unknown, V = unknown> extends HashMap<K, V> {
    // java.util.concurrent.ConcurrentHashMap.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    override put(key: K | null, value: V | null): V | null {
        if (key == null || value == null) {
            throw new NullPointerException();
        }
        return super.put(key, value);
    }

    // java.util.concurrent.ConcurrentHashMap.get(Ljava/lang/Object;)Ljava/lang/Object;
    override get(key: unknown): V | null {
        if (key == null) {
            throw new NullPointerException();
        }
        return super.get(key);
    }

    // java.util.concurrent.ConcurrentHashMap.putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;
    putIfAbsent(key: K | null, value: V | null): V | null {
        if (value == null) {
            throw new NullPointerException();
        }
        return this.get(key) ?? this.put(key, value);
    }
}

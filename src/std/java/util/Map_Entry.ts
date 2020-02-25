// Copied by rs-lazarus from its std/src/java/util/Map_Entry.ts into the Old School RuneScape (rev
// 189) client (built 2020-02-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ObjectOps, interfaceToken } from '../../jvm';

// java.util.Map$Entry
export interface Map_Entry<K = unknown, V = unknown> {
    // java.util.Map$Entry.getKey()Ljava/lang/Object;
    getKey(): K | null;
    // java.util.Map$Entry.getValue()Ljava/lang/Object;
    getValue(): V | null;
    // java.util.Map$Entry.setValue(Ljava/lang/Object;)Ljava/lang/Object;
    setValue(value: V | null): V | null;
}

// Runtime identity of java.util.Map$Entry.
export const Map_Entry = interfaceToken<Map_Entry>('java/util/Map$Entry');

// java.util.Map$Entry.equals(Ljava/lang/Object;)Z
export function entryEquals(entry: Map_Entry, other: unknown): boolean {
    if (entry === other) {
        return true;
    }
    if (!(other instanceof Map_Entry)) {
        return false;
    }
    const key = entry.getKey();
    const otherKey = other.getKey();
    if (key !== otherKey && (key == null || !ObjectOps.equals(key, otherKey))) {
        return false;
    }
    const value = entry.getValue();
    const otherValue = other.getValue();
    return value === otherValue || (value != null && ObjectOps.equals(value, otherValue));
}

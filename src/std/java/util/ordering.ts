// Copied by rs-lazarus from its std/src/java/util/ordering.ts into the Old School RuneScape (rev
// 232) client (built 2025-07-30), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Comparable } from '../lang/Comparable';
import type { Comparator } from './Comparator';

// Natural ordering used by java.util.Arrays, Collections, TreeSet and PriorityQueue.
export function compare<T>(left: T | null, right: T | null, comparator?: Comparator<T> | null): number {
    if (comparator) {
        return comparator.compare(left, right);
    }
    return Comparable.compareTo(left, right);
}

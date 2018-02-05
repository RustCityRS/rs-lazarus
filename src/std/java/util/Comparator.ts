// Copied by rs-lazarus from its std/src/java/util/Comparator.ts into the Old School RuneScape (rev
// 163) client (built 2018-02-05), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';

// java.util.Comparator
export interface Comparator<T = unknown> {
    // java.util.Comparator.compare(Ljava/lang/Object;Ljava/lang/Object;)I
    compare(left: T | null, right: T | null): number;
}

// java.util.Comparator
export const Comparator = {
    // java.util.Comparator.compare(Ljava/lang/Object;Ljava/lang/Object;)I
    compare(receiver: Comparator | null, left: unknown, right: unknown): number {
        return requireNonNull(receiver).compare(left, right);
    },
};

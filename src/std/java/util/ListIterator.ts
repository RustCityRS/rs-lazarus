// Copied by rs-lazarus from its std/src/java/util/ListIterator.ts into the Old School RuneScape
// (rev 163) client (built 2018-02-05), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { Iterator } from './Iterator';

// java.util.ListIterator
export interface ListIterator<T = unknown> extends Iterator<T> {
    // java.util.ListIterator.previous()Ljava/lang/Object;
    previous(): T | null;
    // java.util.ListIterator.add(Ljava/lang/Object;)V
    add(value: T | null): void;
}

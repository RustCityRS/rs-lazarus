// Copied by rs-lazarus from its std/src/java/util/Queue.ts into the Old School RuneScape (rev 181)
// client (built 2019-07-15), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';

// java.util.Queue
export interface Queue<T = unknown> extends Collection<T> {
    // java.util.Queue.offer(Ljava/lang/Object;)Z
    offer(value: T | null): boolean;
    // java.util.Queue.peek()Ljava/lang/Object;
    peek(): T | null;
    // java.util.Collection.isEmpty()Z
    isEmpty(): boolean;
    // java.util.Queue.poll()Ljava/lang/Object;
    poll(): T | null;
}

// Copied by rs-lazarus from its std/src/java/util/concurrent/BlockingQueue.ts into the Old School
// RuneScape (rev 210) client (built 2022-11-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Queue } from '../Queue';

// java.util.concurrent.BlockingQueue
export interface BlockingQueue<T = unknown> extends Queue<T> {
    // java.util.concurrent.BlockingQueue.remainingCapacity()I
    remainingCapacity(): number;
}

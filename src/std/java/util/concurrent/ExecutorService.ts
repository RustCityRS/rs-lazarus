// Copied by rs-lazarus from its std/src/java/util/concurrent/ExecutorService.ts into the Old School
// RuneScape (rev 221) client (built 2024-03-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { List } from '../List';
import type { Callable } from './Callable';
import type { Future } from './Future';
import type { Runnable } from '../../lang/Runnable';

// java.util.concurrent.ExecutorService
export interface ExecutorService {
    // java.util.concurrent.ExecutorService.submit(Ljava/util/concurrent/Callable;)Ljava/util/concurrent/Future;
    // java.util.concurrent.ExecutorService.submit(Ljava/lang/Runnable;)Ljava/util/concurrent/Future;
    submit<T>(task: Callable<T> | Runnable | null): Future<T | null>;

    // java.util.concurrent.ExecutorService.shutdownNow()Ljava/util/List;
    shutdownNow(): List<Runnable>;

    // java.util.concurrent.ExecutorService.shutdown()V
    shutdown(): void;
}

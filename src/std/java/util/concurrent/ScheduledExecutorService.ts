// Copied by rs-lazarus from its std/src/java/util/concurrent/ScheduledExecutorService.ts into the
// Old School RuneScape (rev 160) client (built 2017-11-22), decompiled to TypeScript on 2026-12-09.
// Do not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { ExecutorService } from './ExecutorService';
import type { Future } from './Future';
import type { Runnable } from '../../lang/Runnable';
import type { TimeUnit } from './TimeUnit';

// java.util.concurrent.ScheduledExecutorService
export interface ScheduledExecutorService extends ExecutorService {
    // java.util.concurrent.ScheduledExecutorService.scheduleAtFixedRate(Ljava/lang/Runnable;JJLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;
    scheduleAtFixedRate(task: Runnable | null, delay: bigint, period: bigint, unit: TimeUnit | null): Future;
}

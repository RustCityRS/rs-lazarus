import type { ExecutorService } from './ExecutorService';
import type { Future } from './Future';
import type { Runnable } from '../../lang/Runnable';
import type { TimeUnit } from './TimeUnit';

// java.util.concurrent.ScheduledExecutorService
export interface ScheduledExecutorService extends ExecutorService {
    // java.util.concurrent.ScheduledExecutorService.scheduleAtFixedRate(Ljava/lang/Runnable;JJLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;
    scheduleAtFixedRate(task: Runnable | null, delay: bigint, period: bigint, unit: TimeUnit | null): Future;
}

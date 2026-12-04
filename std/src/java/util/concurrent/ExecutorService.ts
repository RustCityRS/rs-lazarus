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

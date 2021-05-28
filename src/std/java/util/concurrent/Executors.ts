// Copied by rs-lazarus from its std/src/java/util/concurrent/Executors.ts into the Old School
// RuneScape (rev 197) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { ExecutorService } from './ExecutorService';
import type { ScheduledExecutorService } from './ScheduledExecutorService';
import { ThreadPoolExecutor } from './ThreadPoolExecutor';
import { LinkedBlockingQueue } from './LinkedBlockingQueue';
import { TimeUnit } from './TimeUnit';
import { FutureTask } from './FutureTask';
import { Thread } from '../../lang/Thread';
import type { Runnable } from '../../lang/Runnable';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { NullPointerException } from '../../lang/NullPointerException';
import { RejectedExecutionException } from './RejectedExecutionException';

// java.util.concurrent.Executors
export class Executors {
    // java.util.concurrent.Executors.newFixedThreadPool(I)Ljava/util/concurrent/ExecutorService;
    static newFixedThreadPool(threads: number): ExecutorService {
        return new ThreadPoolExecutor(threads, threads, 0n, TimeUnit.MILLISECONDS, new LinkedBlockingQueue(), factory);
    }

    // java.util.concurrent.Executors.newSingleThreadExecutor()Ljava/util/concurrent/ExecutorService;
    static newSingleThreadExecutor(): ExecutorService {
        return new ThreadPoolExecutor(1, 1, 0n, TimeUnit.MILLISECONDS, new LinkedBlockingQueue(), factory);
    }

    // java.util.concurrent.Executors.newScheduledThreadPool(I)Ljava/util/concurrent/ScheduledExecutorService;
    static newScheduledThreadPool(core: number): ScheduledExecutorService {
        return new ScheduledPool(core, 2147483647, 0n, TimeUnit.MILLISECONDS, new LinkedBlockingQueue(), factory);
    }
}

const factory = { newThread: (r: Runnable | null) => new Thread(r) };

// java.util.concurrent.ScheduledThreadPoolExecutor
class ScheduledPool extends ThreadPoolExecutor implements ScheduledExecutorService {
    private readonly periodic = new Set<FutureTask<void>>();

    // java.util.concurrent.ScheduledThreadPoolExecutor.scheduleAtFixedRate(Ljava/lang/Runnable;JJLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;
    scheduleAtFixedRate(task: Runnable | null, delay: bigint, period: bigint, unit: TimeUnit | null): FutureTask<void> {
        if (!task || !unit) {
            throw new NullPointerException();
        }
        if (period <= 0n) {
            throw new IllegalArgumentException();
        }
        if (this.closed) {
            throw new RejectedExecutionException();
        }
        let due = performance.now() + Math.max(0, Number(unit.toMillis(delay)));
        const interval = Number(unit.toMillis(period));
        let timer: ReturnType<typeof setTimeout>;
        const pending = this.periodic;
        const future = new class extends FutureTask<void> {
            // java.util.concurrent.FutureTask.cancel(Z)Z
            override cancel(interrupt: boolean): boolean {
                clearTimeout(timer);
                pending.delete(this);
                return super.cancel(interrupt);
            }
        }({
            call: async () => {
                try {
                    await tick.get();
                } finally {
                    pending.delete(future);
                }
            }
        });
        let tick: FutureTask<void>;
        const schedule = () => {
            timer = setTimeout(() => {
                if (future.isCancelled() || this.closed) {
                    return;
                }
                tick = this.submit<void>(task);
                void tick.get().then(() => {
                    if (!future.isCancelled() && !this.closed) {
                        due += interval;
                        schedule();
                    }
                }, () => {
                    void future.run();
                });
            }, Math.max(0, due - performance.now()));
        };
        pending.add(future);
        schedule();
        return future;
    }

    // java.util.concurrent.ScheduledThreadPoolExecutor.shutdown()V
    override shutdown(): void {
        for (const task of this.periodic) {
            task.cancel(false);
        }
        super.shutdown();
    }
}

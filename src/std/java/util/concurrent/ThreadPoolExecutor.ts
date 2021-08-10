// Copied by rs-lazarus from its std/src/java/util/concurrent/ThreadPoolExecutor.ts into the Old
// School RuneScape (rev 199) client (built 2021-08-10), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Thread } from '../../lang/Thread';
import type { ExecutorService } from './ExecutorService';
import type { BlockingQueue } from './BlockingQueue';
import type { Callable } from './Callable';
import type { ThreadFactory } from './ThreadFactory';
import { TimeUnit } from './TimeUnit';
import type { Runnable } from '../../lang/Runnable';
import { FutureTask } from './FutureTask';
import { RejectedExecutionException } from './RejectedExecutionException';
import { ArrayList } from '../ArrayList';
import { ClassCastException } from '../../lang/ClassCastException';
import { ObjectOps } from '../../../jvm';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { NullPointerException } from '../../lang/NullPointerException';

// java.util.concurrent.ThreadPoolExecutor
export class ThreadPoolExecutor implements ExecutorService {
    private readonly workers = new Set<Thread>();
    protected closed = false;
    private readonly idle = new Set<() => void>();
    private readonly work: BlockingQueue;
    private readonly factory: ThreadFactory;
    private readonly idleMillis: number;

    // java.util.concurrent.ThreadPoolExecutor.<init>(IIJLjava/util/concurrent/TimeUnit;Ljava/util/concurrent/BlockingQueue;Ljava/util/concurrent/ThreadFactory;)V
    constructor(private readonly core: number, private readonly maximum: number, keepAlive: bigint,
        unit: TimeUnit | null, queue: BlockingQueue | null, factory: ThreadFactory | null) {
        if (core < 0 || maximum <= 0 || core > maximum || keepAlive < 0n) {
            throw new IllegalArgumentException();
        }
        if (!queue || !factory || !unit) {
            throw new NullPointerException();
        }
        this.work = queue;
        this.factory = factory;
        this.idleMillis = Number(unit.toMillis(keepAlive));
    }

    // java.util.concurrent.ThreadPoolExecutor.getQueue()Ljava/util/concurrent/BlockingQueue;
    getQueue(): BlockingQueue {
        return this.work;
    }

    // java.util.concurrent.ThreadPoolExecutor.getCorePoolSize()I
    getCorePoolSize(): number {
        return this.core;
    }

    // java.util.concurrent.ThreadPoolExecutor.submit(Ljava/util/concurrent/Callable;)Ljava/util/concurrent/Future;
    // java.util.concurrent.ThreadPoolExecutor.submit(Ljava/lang/Runnable;)Ljava/util/concurrent/Future;
    submit<T>(task: Callable<T> | Runnable | null): FutureTask<T> {
        if (!task) {
            throw new NullPointerException();
        }
        if (this.closed) {
            throw new RejectedExecutionException('Executor shut down');
        }
        const future = new FutureTask(task);
        if (this.workers.size < this.core) {
            this.startWorker(future);
        } else if (this.work.offer(future)) {
            if (this.workers.size === 0) {
                this.startWorker(null);
            } else {
                this.idle.values().next().value?.();
            }
        } else if (this.workers.size < this.maximum) {
            this.startWorker(future);
        } else {
            throw new RejectedExecutionException('Queue full');
        }
        return future;
    }

    // java.util.concurrent.ThreadPoolExecutor.shutdown()V
    shutdown(): void {
        this.closed = true;
        for (const wake of this.idle) {
            wake();
        }
    }

    // java.util.concurrent.ThreadPoolExecutor.shutdownNow()Ljava/util/List;
    shutdownNow(): ArrayList<Runnable> {
        this.shutdown();
        for (const worker of this.workers) {
            worker.interrupt();
        }
        const tasks = new ArrayList<Runnable>();
        for (let task = this.nextTask(); task !== null; task = this.nextTask()) {
            tasks.add(task);
        }
        return tasks;
    }

    // java.util.concurrent.ThreadPoolExecutor.getTask()Ljava/lang/Runnable;
    private nextTask(): Runnable | null {
        const next = this.work.poll();
        if (next === null) {
            return null;
        }
        if (typeof next !== 'object' || !('run' in next) || typeof next.run !== 'function') {
            throw new ClassCastException();
        }
        return next as Runnable;
    }

    // Starts a java.util.concurrent.ThreadPoolExecutor worker through its thread factory.
    private startWorker(first: Runnable | null): void {
        const worker = this.factory.newThread({ run: () => this.runWorker(first) });
        if (!worker) {
            throw new RejectedExecutionException('ThreadFactory returned null');
        }
        this.workers.add(worker);
        worker.start();
    }

    // Runs queued tasks on a java.util.concurrent.ThreadPoolExecutor worker fiber.
    private async runWorker(task: Runnable | null): Promise<void> {
        const fiber = ObjectOps.fiber();
        const worker = Thread.currentThread();
        try {
            for (;;) {
                task ??= this.nextTask();
                if (task) {
                    const result = task.run();
                    if (result instanceof Promise) {
                        await result;
                        ObjectOps.setFiber(fiber);
                    }
                    Thread.interrupted();
                    task = null;
                } else {
                    const timed = this.workers.size > this.core;
                    if (this.closed || (timed && this.idleMillis === 0)) {
                        return;
                    }
                    const expired = await new Promise<boolean>(resolve => {
                        let timer: ReturnType<typeof setTimeout>;
                        const wake = () => {
                            this.idle.delete(wake);
                            clearTimeout(timer);
                            resolve(false);
                        };
                        this.idle.add(wake);
                        if (timed) {
                            timer = setTimeout(() => {
                                this.idle.delete(wake);
                                resolve(true);
                            }, this.idleMillis);
                        }
                    });
                    ObjectOps.setFiber(fiber);
                    if (expired && this.work.isEmpty() && this.workers.size > this.core) {
                        return;
                    }
                }
            }
        } finally {
            this.workers.delete(worker);
        }
    }
}

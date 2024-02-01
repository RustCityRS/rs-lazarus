// Copied by rs-lazarus from its std/src/java/util/concurrent/FutureTask.ts into the Old School
// RuneScape (rev 220) client (built 2024-02-01), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { markInterfaces } from '../../../jvm';
import { Thread } from '../../lang/Thread';
import { Throwable } from '../../lang/Throwable';
import { CancellationException } from './CancellationException';
import { ExecutionException } from './ExecutionException';
import type { Callable } from './Callable';
import type { Future } from './Future';
import type { Runnable } from '../../lang/Runnable';

const enum FutureState {
    New,
    Running,
    Done,
    Failed,
    Cancelled,
}

// java.util.concurrent.FutureTask
export class FutureTask<T = unknown> implements Runnable, Future<T | null> {
    // java.util.concurrent.FutureTask.state:I
    private state: FutureState = FutureState.New;
    private runner: Thread | null = null;
    private result: T | null = null;
    private failure: unknown;
    private waiters: (() => void)[] = [];

    // java.util.concurrent.FutureTask.<init>(Ljava/util/concurrent/Callable;)V
    constructor(private readonly task: Callable<T> | Runnable) {
    }

    // java.util.concurrent.FutureTask.isCancelled()Z
    isCancelled(): boolean {
        return this.state === FutureState.Cancelled;
    }

    // java.util.concurrent.FutureTask.isDone()Z
    isDone(): boolean {
        return this.state !== FutureState.New && this.state !== FutureState.Running;
    }

    // java.util.concurrent.FutureTask.cancel(Z)Z
    cancel(interrupt: boolean): boolean {
        if (this.isDone()) {
            return false;
        }
        this.state = FutureState.Cancelled;
        if (interrupt) {
            this.runner?.interrupt();
        }
        this.signal();
        return true;
    }

    // java.util.concurrent.FutureTask.run()V
    run(): void | Promise<void> {
        if (this.state !== FutureState.New) {
            return;
        }
        this.state = FutureState.Running;
        this.runner = Thread.currentThread();
        try {
            const value = 'call' in this.task ? this.task.call() : this.task.run();
            if (value instanceof Promise) {
                return value.then(result => this.complete(result), error => this.fail(error));
            }
            this.complete(value);
        } catch (error) {
            this.fail(error);
        }
    }

    // java.util.concurrent.FutureTask.set(Ljava/lang/Object;)V
    private complete(value: T | void | null): void {
        this.runner = null;
        if (this.state === FutureState.Running) {
            this.result = value ?? null;
            this.state = FutureState.Done;
            this.signal();
        }
    }

    // java.util.concurrent.FutureTask.setException(Ljava/lang/Throwable;)V
    private fail(error: unknown): void {
        this.runner = null;
        if (this.state === FutureState.Running) {
            this.failure = error;
            this.state = FutureState.Failed;
            this.signal();
        }
    }

    // java.util.concurrent.FutureTask.get()Ljava/lang/Object;
    async get(): Promise<T | null> {
        if (!this.isDone()) {
            await new Promise<void>(resolve => this.waiters.push(resolve));
        }
        if (this.isCancelled()) {
            throw new CancellationException();
        }
        if (this.state === FutureState.Failed) {
            throw new ExecutionException(this.failure instanceof Throwable ? this.failure : String(this.failure));
        }
        return this.result;
    }

    // Wakes threads waiting in java.util.concurrent.FutureTask.get()Ljava/lang/Object;.
    private signal(): void {
        for (const wake of this.waiters) {
            wake();
        }
        this.waiters.length = 0;
    }
}

markInterfaces(FutureTask, 'java/util/concurrent/Future');

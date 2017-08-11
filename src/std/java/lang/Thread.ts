// Copied by rs-lazarus from its std/src/java/lang/Thread.ts into the Old School RuneScape (rev 153)
// client (built 2017-08-11), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ClassLoader } from './ClassLoader';
import { IllegalArgumentException } from './IllegalArgumentException';
import { InterruptedException } from './InterruptedException';
import { ObjectOps } from '../../jvm';
import { resetTimeSlice, setFiberPriority, sleepInternal } from '../../jvm/thread-scheduler';
import { perfSleepEnd, perfSleepStart } from '../../web/perf-overlay';
import type { Runnable } from './Runnable';
import { ThreadGroup } from './ThreadGroup';

const MAIN_THREAD_GROUP = new ThreadGroup('main', null);

// java.lang.Thread
export class Thread implements Runnable {
    private static readonly mainThread = new Thread(null, 'main');
    private static readonly running = new Map<number, Thread>();

    private readonly group: ThreadGroup;
    // java.lang.Thread.name:Ljava/lang/String;
    private readonly name: string;

    // java.lang.Thread.target:Ljava/lang/Runnable;
    private target: Runnable | null;
    // java.lang.Thread.daemon:Z
    private daemon = false;
    // java.lang.Thread.priority:I
    private priority = 5;
    private fiberId = 0;
    private interruptedFlag = false;
    private wakeSleep?: () => void;
    private alive = false;
    private completion: Promise<void> | null = null;
    private contextClassLoader: ClassLoader | null = new ClassLoader();

    // java.lang.Thread.<init>(Ljava/lang/Runnable;Ljava/lang/String;)V
    // java.lang.Thread.<init>(Ljava/lang/ThreadGroup;Ljava/lang/Runnable;Ljava/lang/String;J)V
    constructor(target?: Runnable | null, name?: string);
    constructor(group: ThreadGroup | null, target: Runnable | null, name: string | null, stackSize: bigint);
    constructor(first?: ThreadGroup | Runnable | null, second?: Runnable | string | null, name?: string | null, _stackSize?: bigint) {
        if (name !== undefined) {
            this.group = first instanceof ThreadGroup ? first : MAIN_THREAD_GROUP;
            this.target = typeof second === 'object' ? second : null;
            this.name = name ?? 'Thread';
        } else {
            this.group = MAIN_THREAD_GROUP;
            this.target = first && 'run' in first ? first : null;
            this.name = typeof second === 'string' ? second : 'Thread';
        }
    }

    // java.lang.Thread.currentThread()Ljava/lang/Thread;
    static currentThread(): Thread {
        return Thread.running.get(ObjectOps.fiber()) ?? Thread.mainThread;
    }

    // java.lang.Thread.getThreadGroup()Ljava/lang/ThreadGroup;
    getThreadGroup(): ThreadGroup {
        return this.group;
    }

    // java.lang.Thread.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.lang.Thread.getContextClassLoader()Ljava/lang/ClassLoader;
    getContextClassLoader(): ClassLoader | null {
        return this.contextClassLoader;
    }

    // java.lang.Thread.setContextClassLoader(Ljava/lang/ClassLoader;)V
    setContextClassLoader(cl: ClassLoader | null): void {
        this.contextClassLoader = cl;
    }

    // java.lang.Thread.<init>()V
    // java.lang.Thread.<init>(Ljava/lang/Runnable;)V
    $jdkInit(target?: Runnable | null): void {
        if (target !== undefined) {
            this.target = target;
        }
    }

    // java.lang.Thread.run()V
    run(): void | Promise<void> {
        if (this.target !== null) {
            return this.target.run();
        }
    }

    // java.lang.Thread.start()V
    start(): void {
        if (this.completion !== null) {
            return;
        }
        this.alive = true;
        const fiberId = ObjectOps.allocFiber();
        this.fiberId = fiberId;
        Thread.running.set(fiberId, this);
        setFiberPriority(fiberId, this.priority);
        this.completion = Promise.resolve()
            .then(() => {
                const previous = ObjectOps.fiber();
                ObjectOps.setFiber(fiberId);
                try {
                    return this.run();
                } finally {
                    ObjectOps.setFiber(previous);
                }
            })
            .catch((err) => {
                console.error('[lazarus] Uncaught thread exception:', err);
            })
            .finally(() => {
                Thread.running.delete(fiberId);
                this.alive = false;
                setFiberPriority(fiberId, 5);
                this.fiberId = 0;
            });
    }

    // java.lang.Thread.isAlive()Z
    isAlive(): boolean {
        return this.alive;
    }

    // java.lang.Thread.join()V
    // java.lang.Thread.join(J)V
    async join(timeout = 0n): Promise<void> {
        if (timeout < 0n) {
            throw new RangeError('Negative join timeout');
        }
        if (this.completion === null) {
            return;
        }
        resetTimeSlice(ObjectOps.fiber());
        if (timeout === 0n) {
            await this.completion;
        } else {
            await Promise.race([this.completion, sleepInternal(timeout)]);
        }
    }

    // java.lang.Thread.setDaemon(Z)V
    setDaemon(on: boolean): void {
        this.daemon = on;
    }

    // java.lang.Thread.isDaemon()Z
    isDaemon(): boolean {
        return this.daemon;
    }

    // java.lang.Thread.setPriority(I)V
    setPriority(priority: number): void {
        this.priority = priority | 0;
        if (this.fiberId) {
            setFiberPriority(this.fiberId, this.priority);
        }
    }

    // java.lang.Thread.getPriority()I
    getPriority(): number {
        return this.priority;
    }

    // java.lang.Thread.yield()V
    static async yield(): Promise<void> {
        resetTimeSlice(ObjectOps.fiber());
        await sleepInternal(0n);
    }

    // java.lang.Thread.interrupt()V
    interrupt(): void {
        this.interruptedFlag = true;
        this.wakeSleep?.();
    }

    // java.lang.Thread.stop()V
    // A fiber cannot be killed from outside: wake it like interrupt, so a sleeping loop that checks
    // its own flags (as clients calling stop do when the applet stops) can finish.
    stop(): void {
        this.interrupt();
    }

    // java.lang.Thread.isInterrupted()Z
    isInterrupted(): boolean {
        return this.interruptedFlag;
    }

    // java.lang.Thread.interrupted()Z
    static interrupted(): boolean {
        const current = this.currentThread();
        const result = current.interruptedFlag;
        current.interruptedFlag = false;
        return result;
    }

    // java.lang.Thread.sleep(J)V
    static async sleep(millis: bigint): Promise<void> {
        if (millis < 0n) {
            throw new IllegalArgumentException('timeout value is negative');
        }
        const thread = this.currentThread();
        if (!thread.interruptedFlag) {
            const fiber = ObjectOps.fiber();
            resetTimeSlice(fiber);
            perfSleepStart(fiber);
            await sleepInternal(millis, wake => {
                thread.wakeSleep = wake;
            });
            perfSleepEnd(fiber);
            thread.wakeSleep = undefined;
        }
        if (thread.interruptedFlag) {
            thread.interruptedFlag = false;
            throw new InterruptedException();
        }
    }
}

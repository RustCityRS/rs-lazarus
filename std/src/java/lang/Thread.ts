import { ObjectOps } from '../../jvm';
import { resetTimeSlice, setFiberPriority, sleepInternal } from '../../jvm/thread-scheduler';
import type { Runnable } from './Runnable';
import { ThreadGroup } from './ThreadGroup';

const MAIN_THREAD_GROUP = new ThreadGroup('main', null);

// java.lang.Thread
export class Thread implements Runnable {
    private static readonly mainThread = new Thread(null, 'main');
    // java.lang.Thread.target:Ljava/lang/Runnable;
    private target: Runnable | null;
    // java.lang.Thread.name:Ljava/lang/String;
    private name: string;
    // java.lang.Thread.daemon:Z
    private daemon = false;
    // java.lang.Thread.priority:I
    private priority = 5;
    private fiberId = 0;
    private alive = false;
    private completion: Promise<void> | null = null;

    // java.lang.Thread.<init>(Ljava/lang/Runnable;Ljava/lang/String;)V
    constructor(target?: Runnable | null, name = 'Thread') {
        this.target = target ?? null;
        this.name = name;
    }

    // java.lang.Thread.currentThread()Ljava/lang/Thread;
    static currentThread(): Thread {
        return Thread.mainThread;
    }

    // java.lang.Thread.getThreadGroup()Ljava/lang/ThreadGroup;
    getThreadGroup(): ThreadGroup {
        return MAIN_THREAD_GROUP;
    }

    // java.lang.Thread.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // java.lang.Thread.<init>()V
    // java.lang.Thread.<init>(Ljava/lang/Runnable;)V
    $jdkInit(target?: Runnable | null): void {
        if (target !== undefined) this.target = target;
    }

    // java.lang.Thread.run()V
    run(): void | Promise<void> {
        if (this.target !== null) {
            return this.target.run();
        }
    }

    // java.lang.Thread.start()V
    start(): void {
        if (this.completion !== null) return;
        this.alive = true;
        const fiberId = ObjectOps.allocFiber();
        this.fiberId = fiberId;
        setFiberPriority(fiberId, this.priority);
        this.completion = Promise.resolve()
            .then(() => {
                ObjectOps.setFiber(fiberId);
                return this.run();
            })
            .catch((err) => {
                console.error('[lazarus] Uncaught thread exception:', err);
            })
            .finally(() => {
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
        if (timeout < 0n) throw new RangeError('Negative join timeout');
        if (this.completion === null) return;
        resetTimeSlice(ObjectOps.fiber());
        if (timeout === 0n) await this.completion;
        else await Promise.race([this.completion, sleepInternal(timeout)]);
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
        if (this.fiberId) setFiberPriority(this.fiberId, this.priority);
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

    // java.lang.Thread.sleep(J)V
    static async sleep(millis: bigint): Promise<void> {
        resetTimeSlice(ObjectOps.fiber());
        if (millis <= 0n) {
            await sleepInternal(0n);
            return;
        }
        await sleepInternal(millis);
    }
}

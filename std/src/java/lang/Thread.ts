import { ObjectOps } from '../../jvm/object';
import type { Runnable } from './Runnable';
import { ThreadGroup } from './ThreadGroup';

// Browser task/sleep scheduler using a reusable MessageChannel trampoline to avoid Chromium's 4 ms
// nested setTimeout clamp and yield cleanly on zero-delay sleeps.
let timerChannel: MessageChannel | undefined;
const pendingSleeps: Array<{ delay: number; resolve: () => void }> = [];

function ensureTimerChannel(): MessageChannel {
    if (timerChannel === undefined) {
        timerChannel = new MessageChannel();
        timerChannel.port1.onmessage = () => {
            const next = pendingSleeps.shift();
            if (!next) return;
            if (next.delay <= 0) {
                next.resolve();
            } else {
                setTimeout(next.resolve, next.delay);
            }
        };
    }
    return timerChannel;
}

async function sleepInternal(milliseconds: bigint): Promise<void> {
    while (milliseconds > 2147483647n) {
        await new Promise<void>((resolve) => setTimeout(resolve, 2147483647));
        milliseconds -= 2147483647n;
    }
    const delay = globalThis.Number(milliseconds);
    if (typeof MessageChannel !== 'undefined') {
        const ch = ensureTimerChannel();
        await new Promise<void>((resolve) => {
            pendingSleeps.push({ delay, resolve });
            ch.port2.postMessage(0);
        });
    } else {
        await new Promise<void>((resolve) => setTimeout(resolve, Math.max(0, delay)));
    }
}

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
            });
    }

    // java.lang.Thread.isAlive()Z
    isAlive(): boolean {
        return this.alive;
    }

    // java.lang.Thread.join()V
    async join(): Promise<void> {
        if (this.completion !== null) {
            await this.completion;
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
    }

    // java.lang.Thread.getPriority()I
    getPriority(): number {
        return this.priority;
    }

    // java.lang.Thread.yield()V
    static async yield(): Promise<void> {
        await sleepInternal(0n);
    }

    // java.lang.Thread.sleep(J)V
    static async sleep(millis: bigint): Promise<void> {
        if (millis <= 0n) {
            await sleepInternal(0n);
            return;
        }
        await sleepInternal(millis);
    }
}

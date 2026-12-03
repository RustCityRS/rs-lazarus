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

/** java.lang.Thread.sleep(J)V and yield()V on the browser event loop. */
export async function sleepInternal(milliseconds: bigint): Promise<void> {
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

// A JVM background thread can be preempted between jobs. Awaiting an uncontended monitor
// only queues a microtask, so a continuously nonempty cache queue would monopolize a browser task.
const deadlines = new Map<number, number>();
const SLICE_MS = 3;

/** java.lang.Thread.setPriority(I)V. Only below-normal threads get a cooperative time slice. */
export function setFiberPriority(fiber: number, priority: number): void {
    if (priority < 5) deadlines.set(fiber, 0);
    else deadlines.delete(fiber);
}

/** A blocking Java operation ends this thread's current CPU time slice. */
export function resetTimeSlice(fiber: number): void {
    if (deadlines.has(fiber)) deadlines.set(fiber, 0);
}

/** JVM monitor acquisition is a scheduling point before ownership is granted. */
export function backgroundCheckpoint(fiber: number): Promise<void> | undefined {
    const end = deadlines.get(fiber);
    if (end === undefined) return;
    const now = performance.now();
    if (end === 0) deadlines.set(fiber, now + SLICE_MS);
    else if (now >= end) {
        deadlines.set(fiber, 0);
        return sleepInternal(0n);
    }
}

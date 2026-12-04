// Browser task/sleep scheduler using a reusable MessageChannel trampoline to avoid Chromium's 4 ms
// nested setTimeout clamp and yield cleanly on zero-delay sleeps.
let timerChannel: MessageChannel | undefined;
const pendingSleeps: Array<{ delay: number; resolve: () => void; timer?: ReturnType<typeof setTimeout>; cancelled?: boolean }> = [];

/** When each fiber sleeping now is due to wake (performance.now() time). Zero-delay sleeps are due at once. */
const wakeups: number[] = [];

function ensureTimerChannel(): MessageChannel {
    if (timerChannel === undefined) {
        timerChannel = new MessageChannel();
        timerChannel.port1.onmessage = () => {
            const next = pendingSleeps.shift();
            if (!next || next.cancelled) return;
            if (next.delay <= 0) {
                next.resolve();
            } else {
                next.timer = setTimeout(next.resolve, next.delay);
            }
        };
    }
    return timerChannel;
}

/** java.lang.Thread.sleep(J)V and yield()V on the browser event loop. */
export async function sleepInternal(milliseconds: bigint, onWait?: (wake: () => void) => void): Promise<void> {
    let interrupted = false;
    do {
        const chunk = milliseconds > 2147483647n ? 2147483647n : milliseconds;
        const delay = Math.max(0, Number(chunk));
        const due = performance.now() + delay;
        wakeups.push(due);
        try {
            await new Promise<void>(resolve => {
                const pending: (typeof pendingSleeps)[number] = { delay, resolve };
                onWait?.(() => {
                    interrupted = true;
                    pending.cancelled = true;
                    clearTimeout(pending.timer);
                    resolve();
                });
                if (typeof MessageChannel !== 'undefined') {
                    pendingSleeps.push(pending);
                    ensureTimerChannel().port2.postMessage(0);
                } else {
                    pending.timer = setTimeout(resolve, delay);
                }
            });
        } finally {
            const i = wakeups.indexOf(due);
            if (i >= 0) {
                wakeups.splice(i, 1);
            }
        }
        milliseconds -= chunk;
    } while (milliseconds > 0n && !interrupted);
}

// A JVM background thread can be preempted between jobs. Awaiting an uncontended monitor
// only queues a microtask, so a continuously nonempty cache queue would monopolize a browser task.
//
// A below-normal thread gives up the JS thread at a monitor only when something is waiting for it:
// a sleeping fiber whose time has come, or the browser after about a display frame without a turn.
// The clients' game loops run below normal too (GameShell sets priority 1), and a slow frame must
// not stop every few milliseconds when nothing else is ready to run.
const sliceStarts = new Map<number, number>();
/** The least a below-normal thread runs before a waiting fiber or the browser takes the JS thread. */
const SLICE_MS = 3;
/** How long the browser may go without a turn: about one display frame, as java.awt.EventQueue allows. */
const BROWSER_TURN_MS = 16;

let turnProbe: MessageChannel | undefined;
/** When the browser-turn probe was posted, or -1 when it has run (the browser has had a turn since). */
let turnProbeAt = -1;

function armTurnProbe(now: number): void {
    if (turnProbeAt >= 0) return;
    turnProbeAt = now;
    if (typeof MessageChannel === 'undefined') {
        setTimeout(() => {
            turnProbeAt = -1;
        }, 0);
        return;
    }
    if (turnProbe === undefined) {
        turnProbe = new MessageChannel();
        turnProbe.port1.onmessage = () => {
            turnProbeAt = -1;
        };
        // Node and Bun: a listening port would otherwise keep the process alive.
        (turnProbe.port1 as { unref?: () => void }).unref?.();
    }
    turnProbe.port2.postMessage(0);
}

/** Whether a sleeping fiber is due or the browser is owed a turn. */
function othersWaiting(now: number): boolean {
    for (let i = 0; i < wakeups.length; i++) {
        if (wakeups[i] <= now) return true;
    }
    if (turnProbeAt < 0) {
        armTurnProbe(now);
        return false;
    }
    return now - turnProbeAt >= BROWSER_TURN_MS;
}

/** java.lang.Thread.setPriority(I)V. Only below-normal threads get a cooperative time slice. */
export function setFiberPriority(fiber: number, priority: number): void {
    if (priority < 5) sliceStarts.set(fiber, 0);
    else sliceStarts.delete(fiber);
}

/** A blocking Java operation ends this thread's current CPU time slice. */
export function resetTimeSlice(fiber: number): void {
    if (sliceStarts.has(fiber)) sliceStarts.set(fiber, 0);
}

/** JVM monitor acquisition is a scheduling point before ownership is granted. */
export function backgroundCheckpoint(fiber: number): Promise<void> | undefined {
    const start = sliceStarts.get(fiber);
    if (start === undefined) return;
    const now = performance.now();
    if (start === 0) {
        sliceStarts.set(fiber, now);
        armTurnProbe(now);
        return;
    }
    if (now - start < SLICE_MS || !othersWaiting(now)) return;
    sliceStarts.set(fiber, 0);
    return sleepInternal(0n);
}

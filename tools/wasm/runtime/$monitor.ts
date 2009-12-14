// Java monitors for the WasmGC build: synchronized blocks and Object.wait on objects of the
// client's classes, without a call out to JavaScript for each (the client's config lookups enter
// two per call, ~60k a second in-game). Not std: a support file, compiled at src/$wasm/$monitor.ts.
// The front end turns ObjectOps.enterMonitor / monitorExit / wait into calls of these when the
// client locks objects of its own classes; those classes get a lock (Lockable, $Lockable.ts).
// Any other object (an array, a runtime object, a class whose superclass is a runtime class) keeps
// std's monitor (jvm/object.ts), as do notify and notifyAll, which only wake waits.
//
// As std's: threads take turns on one JS thread, so a monitor is contended only while its owner
// is suspended inside it; a contended enter waits (monitor_block) until the owner leaves. std runs
// the scheduler's time-slice checkpoint at every enter; here at every 64th (a clock read is a call
// out), about once a millisecond in-game, within the 3 ms slice.

import { ObjectOps, type int, type long } from '../std/jvm';
import { Lockable } from './$Lockable';
import { current_fiber, monitor_block, monitor_checkpoint, monitor_release, monitor_wait } from './$native';

export class Monitor {
    /** Enters until the next time-slice checkpoint. */
    private static untilCheckpoint: int = 64;

    /** monitorenter in a method that may suspend: waits for a monitor another thread holds. */
    static enter(target: unknown, fiber: number): unknown {
        if (!(target instanceof Lockable)) {
            return ObjectOps.enterMonitor(target, fiber);
        }
        const f: number = fiber !== 0 ? fiber : current_fiber();
        Monitor.untilCheckpoint = (Monitor.untilCheckpoint - 1) | 0;
        if (Monitor.untilCheckpoint <= 0) {
            Monitor.untilCheckpoint = 64;
            monitor_checkpoint(f);
        }
        const fi: int = f | 0;
        while (true) {
            const owner: int = target.lockOwner;
            if (owner === 0) {
                target.lockOwner = fi;
                target.lockCount = 1;
                break;
            }
            if (owner === fi) {
                target.lockCount = (target.lockCount + 1) | 0;
                break;
            }
            target.lockWaiters = (target.lockWaiters + 1) | 0;
            monitor_block(target);
            target.lockWaiters = (target.lockWaiters - 1) | 0;
        }
        ObjectOps.setFiber(f);
        return null;
    }

    /**
     * monitorenter in a method that cannot suspend: it cannot wait, so a monitor another
     * (suspended) thread holds is gone on without, as std's enterMonitor does there.
     */
    static enterSync(target: unknown, fiber: number): unknown {
        if (!(target instanceof Lockable)) {
            return ObjectOps.enterMonitor(target, fiber);
        }
        const fi: int = (fiber !== 0 ? fiber : current_fiber()) | 0;
        const owner: int = target.lockOwner;
        if (owner === 0) {
            target.lockOwner = fi;
            target.lockCount = 1;
        } else if (owner === fi) {
            target.lockCount = (target.lockCount + 1) | 0;
        }
        return null;
    }

    /** monitorexit: the last exit of the owner releases the monitor and wakes a waiting thread. */
    static exit(target: unknown, fiber: number): void {
        if (!(target instanceof Lockable)) {
            ObjectOps.monitorExit(target, fiber);
            return;
        }
        const owner: int = target.lockOwner;
        if (owner === 0) {
            return;
        }
        const fi: int = (fiber !== 0 ? fiber : current_fiber()) | 0;
        if (owner !== fi) {
            return;
        }
        const c: int = (target.lockCount - 1) | 0;
        if (c > 0) {
            target.lockCount = c;
            return;
        }
        target.lockOwner = 0;
        target.lockCount = 0;
        if (target.lockWaiters > 0) {
            monitor_release(target);
        }
    }

    /**
     * java.lang.Object.wait: the owner lets the monitor go while it waits for a notify (std's
     * wait, which notify and notifyAll wake), then takes it back at the depth it had.
     */
    static wait(target: unknown, timeout: long, fiber: number): void {
        const f: number = fiber !== 0 ? fiber : current_fiber();
        if (!(target instanceof Lockable)) {
            monitor_wait(target, timeout, f);
            ObjectOps.setFiber(f);
            return;
        }
        const fi: int = f | 0;
        let saved: int = 0;
        if (target.lockOwner === fi) {
            saved = target.lockCount;
            target.lockOwner = 0;
            target.lockCount = 0;
            if (target.lockWaiters > 0) {
                monitor_release(target);
            }
        }
        monitor_wait(target, timeout, f);
        if (saved > 0) {
            while (target.lockOwner !== 0 && target.lockOwner !== fi) {
                target.lockWaiters = (target.lockWaiters + 1) | 0;
                monitor_block(target);
                target.lockWaiters = (target.lockWaiters - 1) | 0;
            }
            target.lockOwner = fi;
            target.lockCount = saved;
        }
        ObjectOps.setFiber(f);
    }
}

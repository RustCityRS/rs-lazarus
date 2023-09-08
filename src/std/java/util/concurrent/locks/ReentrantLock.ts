// Copied by rs-lazarus from its std/src/java/util/concurrent/locks/ReentrantLock.ts into the Old
// School RuneScape (rev 217) client (built 2023-09-08), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { ObjectOps } from '../../../../jvm';
import { IllegalMonitorStateException } from '../../../lang/IllegalMonitorStateException';

// java.util.concurrent.locks.ReentrantLock
export class ReentrantLock {
    private owner: number | undefined;
    private holds = 0;
    private readonly waiters: { fiber: number; wake(): void }[] = [];

    // java.util.concurrent.locks.ReentrantLock.tryLock()Z
    tryLock(): boolean {
        const fiber = ObjectOps.fiber();
        if (this.owner !== undefined && this.owner !== fiber) {
            return false;
        }
        this.owner = fiber;
        this.holds++;
        return true;
    }

    // java.util.concurrent.locks.ReentrantLock.lock()V
    lock(): void | Promise<void> {
        if (this.tryLock()) {
            return;
        }
        const fiber = ObjectOps.fiber();
        return new Promise<void>(wake => this.waiters.push({ fiber, wake }));
    }

    // java.util.concurrent.locks.ReentrantLock.unlock()V
    unlock(): void {
        if (this.owner !== ObjectOps.fiber()) {
            throw new IllegalMonitorStateException();
        }
        if (--this.holds !== 0) {
            return;
        }
        const next = this.waiters.shift();
        this.owner = next?.fiber;
        if (next) {
            this.holds = 1;
            next.wake();
        }
    }
}

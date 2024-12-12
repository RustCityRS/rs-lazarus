// Copied by rs-lazarus from its std/src/java/lang/ThreadLocal.ts into the Old School RuneScape (rev
// 228) client (built 2024-12-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Thread } from './Thread';

// java.lang.ThreadLocal
export class ThreadLocal<T = unknown> {
    private readonly values = new WeakMap<Thread, T | null>();

    // java.lang.ThreadLocal.initialValue()Ljava/lang/Object;
    protected initialValue(): T | null {
        return null;
    }

    // java.lang.ThreadLocal.get()Ljava/lang/Object;
    get(): T | null {
        const thread = Thread.currentThread();
        if (this.values.has(thread)) {
            return this.values.get(thread)!;
        }
        const value = this.initialValue();
        this.values.set(thread, value);
        return value;
    }

    // java.lang.ThreadLocal.set(Ljava/lang/Object;)V
    set(value: T | null): void {
        this.values.set(Thread.currentThread(), value);
    }

    // java.lang.ThreadLocal.remove()V
    remove(): void {
        this.values.delete(Thread.currentThread());
    }
}

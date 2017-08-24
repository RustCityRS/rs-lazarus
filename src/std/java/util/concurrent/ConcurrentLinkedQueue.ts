// Copied by rs-lazarus from its std/src/java/util/concurrent/ConcurrentLinkedQueue.ts into the Old
// School RuneScape (rev 154) client (built 2017-08-24), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../../jvm';
import { IllegalStateException } from '../../lang/IllegalStateException';
import { AbstractQueue } from '../AbstractQueue';
import type { Iterator } from '../Iterator';
import { NoSuchElementException } from '../NoSuchElementException';

// Host entry for java.util.concurrent.ConcurrentLinkedQueue.
interface Entry<T> {
    readonly value: T;
}

// java.util.concurrent.ConcurrentLinkedQueue
export class ConcurrentLinkedQueue<T = unknown> extends AbstractQueue<T> {
    // Each insertion has its own entry so duplicate values can be removed independently.
    private readonly entries = new Set<Entry<T>>();

    // java.util.concurrent.ConcurrentLinkedQueue.offer(Ljava/lang/Object;)Z
    override offer(value: T | null): boolean {
        this.entries.add({ value: requireNonNull(value) });
        return true;
    }

    // java.util.concurrent.ConcurrentLinkedQueue.poll()Ljava/lang/Object;
    override poll(): T | null {
        const first = this.entries.values().next();
        if (first.done) {
            return null;
        }
        this.entries.delete(first.value);
        return first.value.value;
    }

    // java.util.concurrent.ConcurrentLinkedQueue.peek()Ljava/lang/Object;
    override peek(): T | null {
        return this.entries.values().next().value?.value ?? null;
    }

    // java.util.concurrent.ConcurrentLinkedQueue.size()I
    override size(): number {
        return this.entries.size;
    }

    // java.util.concurrent.ConcurrentLinkedQueue.iterator()Ljava/util/Iterator;
    override iterator(): Iterator<T> {
        const entries = this.entries;
        const cursor = entries.values();
        let next = cursor.next();
        let last: Entry<T> | undefined;
        return {
            // java.util.Iterator.hasNext()Z
            hasNext: () => !next.done,
            // java.util.Iterator.next()Ljava/lang/Object;
            next: () => {
                if (next.done) {
                    throw new NoSuchElementException();
                }
                last = next.value;
                next = cursor.next();
                return last.value;
            },
            // java.util.Iterator.remove()V
            remove: () => {
                if (last === undefined) {
                    throw new IllegalStateException();
                }
                entries.delete(last);
                last = undefined;
            },
        };
    }
}

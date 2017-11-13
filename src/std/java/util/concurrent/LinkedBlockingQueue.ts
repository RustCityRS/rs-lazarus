// Copied by rs-lazarus from its std/src/java/util/concurrent/LinkedBlockingQueue.ts into the Old
// School RuneScape (rev 158) client (built 2017-11-13), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { AbstractQueue } from '../AbstractQueue';
import type { Iterator } from '../Iterator';
import { ConcurrentLinkedQueue } from './ConcurrentLinkedQueue';
import type { BlockingQueue } from './BlockingQueue';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { NullPointerException } from '../../lang/NullPointerException';

// java.util.concurrent.LinkedBlockingQueue
export class LinkedBlockingQueue<T = unknown> extends AbstractQueue<T> implements BlockingQueue<T> {
    private readonly entries = new ConcurrentLinkedQueue<T>();

    // java.util.concurrent.LinkedBlockingQueue.<init>()V
    // java.util.concurrent.LinkedBlockingQueue.<init>(I)V
    constructor(private readonly capacity = 2147483647) {
        super();
        if (capacity <= 0) {
            throw new IllegalArgumentException();
        }
    }

    // java.util.concurrent.LinkedBlockingQueue.remainingCapacity()I
    remainingCapacity(): number {
        return this.capacity - this.size();
    }

    // java.util.concurrent.LinkedBlockingQueue.offer(Ljava/lang/Object;)Z
    override offer(value: T | null): boolean {
        if (value === null) {
            throw new NullPointerException();
        }
        return this.remainingCapacity() > 0 && this.entries.offer(value);
    }

    // java.util.concurrent.LinkedBlockingQueue.poll()Ljava/lang/Object;
    override poll(): T | null {
        return this.entries.poll();
    }

    // java.util.concurrent.LinkedBlockingQueue.peek()Ljava/lang/Object;
    override peek(): T | null {
        return this.entries.peek();
    }

    // java.util.concurrent.LinkedBlockingQueue.size()I
    override size(): number {
        return this.entries.size();
    }

    // java.util.concurrent.LinkedBlockingQueue.iterator()Ljava/util/Iterator;
    override iterator(): Iterator<T> {
        return this.entries.iterator();
    }
}

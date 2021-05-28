// Copied by rs-lazarus from its std/src/java/util/AbstractQueue.ts into the Old School RuneScape
// (rev 196) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { IllegalStateException } from '../lang/IllegalStateException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { ObjectOps, requireNonNull } from '../../jvm';
import type { Collection } from './Collection';
import type { Iterator } from './Iterator';
import { NoSuchElementException } from './NoSuchElementException';
import type { Queue } from './Queue';

// java.util.AbstractQueue
export abstract class AbstractQueue<T = unknown> implements Queue<T> {
    // java.util.AbstractQueue.<init>()V
    $jdkInit(): void {
    }

    // java.util.Queue.offer(Ljava/lang/Object;)Z
    abstract offer(value: T | null): boolean;

    // java.util.Queue.poll()Ljava/lang/Object;
    abstract poll(): T | null;

    // java.util.Queue.peek()Ljava/lang/Object;
    abstract peek(): T | null;

    // java.util.AbstractCollection.size()I
    abstract size(): number;

    // java.util.AbstractCollection.iterator()Ljava/util/Iterator;
    abstract iterator(): Iterator<T> | null;

    // java.util.AbstractCollection.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean {
        const iterator = this.iterator()!;
        while (iterator.hasNext()) {
            const item = iterator.next();
            if (value === item || (value != null && ObjectOps.equals(value, item))) {
                return true;
            }
        }
        return false;
    }

    // java.util.AbstractCollection.remove(Ljava/lang/Object;)Z
    remove(value: unknown): boolean {
        const iterator = this.iterator()!;
        while (iterator.hasNext()) {
            const item = iterator.next();
            if (value === item || (value != null && ObjectOps.equals(value, item))) {
                iterator.remove();
                return true;
            }
        }
        return false;
    }

    // java.util.AbstractQueue.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean {
        if (!this.offer(value)) {
            throw new IllegalStateException('Queue full');
        }
        return true;
    }

    // java.util.AbstractQueue.addAll(Ljava/util/Collection;)Z
    addAll(collection: Collection<T> | null): boolean {
        const source = requireNonNull(collection);
        if (source === this) {
            throw new IllegalArgumentException();
        }
        const it = requireNonNull(source.iterator());
        let changed = false;
        while (it.hasNext()) {
            if (this.add(it.next())) {
                changed = true;
            }
        }
        return changed;
    }

    // java.util.AbstractCollection.isEmpty()Z
    isEmpty(): boolean {
        return this.size() === 0;
    }

    // java.util.AbstractQueue.remove()Ljava/lang/Object;
    removeHead(): T | null {
        const value = this.poll();
        if (value === null) {
            throw new NoSuchElementException();
        }
        return value;
    }

    // java.util.AbstractQueue.clear()V
    clear(): void {
        while (this.poll() !== null) { }
    }

    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null> | null {
        const items: Array<T | null> = [];
        const iterator = this.iterator()!;
        while (iterator.hasNext()) {
            items.push(iterator.next());
        }
        return items;
    }
}

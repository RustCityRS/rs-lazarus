// Copied by rs-lazarus from its std/src/java/util/concurrent/ArrayBlockingQueue.ts into the Old
// School RuneScape (rev 210) client (built 2022-11-21), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { IllegalStateException } from '../../lang/IllegalStateException';
import { NullPointerException } from '../../lang/NullPointerException';
import { AbstractQueue } from '../AbstractQueue';
import type { Iterator } from '../Iterator';
import { NoSuchElementException } from '../NoSuchElementException';
import type { BlockingQueue } from './BlockingQueue';

// java.util.concurrent.ArrayBlockingQueue
export class ArrayBlockingQueue<T = unknown> extends AbstractQueue<T> implements BlockingQueue<T> {
    private readonly items: (T | null)[];
    private head = 0;
    private tail = 0;
    private count = 0;
    // Created only if an iterator needs to distinguish separate insertions of the same value.
    private ids?: Float64Array;
    private serial = 0;

    // java.util.concurrent.ArrayBlockingQueue.<init>(I)V
    constructor(capacity: number) {
        super();
        if (capacity <= 0) {
            throw new IllegalArgumentException();
        }
        this.items = new Array(capacity).fill(null);
    }

    // java.util.concurrent.ArrayBlockingQueue.inc(I)I
    private nextIndex(i: number): number {
        return i + 1 === this.items.length ? 0 : i + 1;
    }

    // java.util.concurrent.ArrayBlockingQueue.offer(Ljava/lang/Object;)Z
    override offer(value: T | null): boolean {
        if (value === null) {
            throw new NullPointerException();
        }
        if (this.count === this.items.length) {
            return false;
        }
        this.items[this.tail] = value;
        if (this.ids) {
            this.ids[this.tail] = ++this.serial;
        }
        this.tail = this.nextIndex(this.tail);
        this.count++;
        return true;
    }

    // java.util.concurrent.ArrayBlockingQueue.poll()Ljava/lang/Object;
    override poll(): T | null {
        if (this.count === 0) {
            return null;
        }
        const result = this.items[this.head];
        this.items[this.head] = null;
        this.head = this.nextIndex(this.head);
        this.count--;
        return result;
    }

    // java.util.concurrent.ArrayBlockingQueue.peek()Ljava/lang/Object;
    override peek(): T | null {
        return this.items[this.head];
    }

    // java.util.concurrent.ArrayBlockingQueue.size()I
    override size(): number {
        return this.count;
    }

    // java.util.concurrent.ArrayBlockingQueue.remainingCapacity()I
    remainingCapacity(): number {
        return this.items.length - this.count;
    }

    // java.util.concurrent.ArrayBlockingQueue.removeAt(I)V
    private removeAt(index: number): void {
        if (index === this.head) {
            this.poll();
            return;
        }
        for (let next = this.nextIndex(index); next !== this.tail; next = this.nextIndex(index)) {
            this.items[index] = this.items[next];
            if (this.ids) {
                this.ids[index] = this.ids[next];
            }
            index = next;
        }
        this.tail = index;
        this.items[index] = null;
        this.count--;
    }

    // java.util.concurrent.ArrayBlockingQueue.iterator()Ljava/util/Iterator;
    override iterator(): Iterator<T> {
        if (!this.ids) {
            this.ids = new Float64Array(this.items.length);
            for (let i = 0, slot = this.head; i < this.count; i++, slot = this.nextIndex(slot)) {
                this.ids[slot] = ++this.serial;
            }
        }
        const ids = this.ids;
        let next = this.head;
        let nextId = this.count ? ids[next] : 0;
        let nextValue = this.items[next];
        let lastId = 0;
        return {
            hasNext: () => nextId !== 0,
            next: () => {
                if (nextId === 0) {
                    throw new NoSuchElementException();
                }
                const result = nextValue;
                lastId = nextId;
                const candidate = this.nextIndex(next);
                nextId = 0;
                if (this.items[candidate] !== null && ids[candidate] === lastId + 1) {
                    next = candidate;
                    nextId = ids[next];
                } else {
                    for (let i = 0, slot = this.head; i < this.count; i++, slot = this.nextIndex(slot)) {
                        if (ids[slot] > lastId) {
                            next = slot;
                            nextId = ids[slot];
                            break;
                        }
                    }
                }
                nextValue = this.items[next];
                return result;
            },
            remove: () => {
                if (lastId === 0) {
                    throw new IllegalStateException();
                }
                for (let i = 0, slot = this.head; i < this.count; i++, slot = this.nextIndex(slot)) {
                    if (ids[slot] === lastId) {
                        this.removeAt(slot);
                        break;
                    }
                }
                lastId = 0;
            },
        };
    }
}

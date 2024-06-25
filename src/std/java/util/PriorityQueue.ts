// Copied by rs-lazarus from its std/src/java/util/PriorityQueue.ts into the Old School RuneScape
// (rev 223) client (built 2024-06-25), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { compare } from './ordering';
import { AbstractQueue } from './AbstractQueue';
import type { Comparator } from './Comparator';
import type { Iterator } from './Iterator';
import { NullPointerException } from '../lang/NullPointerException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NoSuchElementException } from './NoSuchElementException';
import { IllegalStateException } from '../lang/IllegalStateException';
import { ConcurrentModificationException } from './ConcurrentModificationException';

// java.util.PriorityQueue
export class PriorityQueue<T = unknown> extends AbstractQueue<T> {
    private readonly heap: T[] = [];
    private version = 0;

    // java.util.PriorityQueue.<init>(ILjava/util/Comparator;)V
    constructor(capacity = 11, private readonly comparator: Comparator<T> | null = null) {
        super();
        if (capacity < 1) {
            throw new IllegalArgumentException();
        }
    }

    // java.util.PriorityQueue.size()I
    override size(): number {
        return this.heap.length;
    }

    // java.util.PriorityQueue.peek()Ljava/lang/Object;
    override peek(): T | null {
        return this.heap[0] ?? null;
    }

    // java.util.PriorityQueue.clear()V
    override clear(): void {
        this.version++;
        this.heap.length = 0;
    }

    // java.util.PriorityQueue.offer(Ljava/lang/Object;)Z
    override offer(value: T | null): boolean {
        if (value == null) {
            throw new NullPointerException();
        }
        this.heap.push(value);
        this.up(this.heap.length - 1, value);
        this.version++;
        return true;
    }

    // java.util.PriorityQueue.poll()Ljava/lang/Object;
    override poll(): T | null {
        if (!this.heap.length) {
            return null;
        }
        const head = this.heap[0];
        this.removeAt(0);
        return head;
    }

    // java.util.PriorityQueue.iterator()Ljava/util/Iterator;
    override iterator(): Iterator<T> {
        const items = this.heap.slice();
        let cursor = 0, last = -1, version = this.version;
        const check = () => {
            if (version !== this.version) {
                throw new ConcurrentModificationException();
            }
        };
        return {
            hasNext: () => cursor < items.length,
            next: () => {
                check();
                if (cursor >= items.length) {
                    throw new NoSuchElementException();
                }
                last = cursor++;
                return items[last];
            },
            remove: () => {
                check();
                if (last < 0) {
                    throw new IllegalStateException();
                }
                this.removeAt(this.heap.indexOf(items[last]));
                version = this.version;
                last = -1;
            },
        };
    }

    // java.util.PriorityQueue.siftUp(ILjava/lang/Object;)V
    private up(i: number, value: T): void {
        while (i > 0) {
            const parent = (i - 1) >>> 1;
            if (compare(value, this.heap[parent], this.comparator) >= 0) {
                break;
            }
            this.heap[i] = this.heap[parent];
            i = parent;
        }
        this.heap[i] = value;
    }

    // Removes an indexed java.util.PriorityQueue entry and restores heap order.
    private removeAt(i: number): void {
        const last = this.heap.pop()!;
        this.version++;
        if (i === this.heap.length) {
            return;
        }
        const start = i, half = this.heap.length >>> 1;
        while (i < half) {
            let child = i * 2 + 1;
            if (child + 1 < this.heap.length && compare(this.heap[child], this.heap[child + 1], this.comparator) > 0) {
                child++;
            }
            if (compare(last, this.heap[child], this.comparator) <= 0) {
                break;
            }
            this.heap[i] = this.heap[child];
            i = child;
        }
        if (i === start) {
            this.up(i, last);
        } else {
            this.heap[i] = last;
        }
    }
}

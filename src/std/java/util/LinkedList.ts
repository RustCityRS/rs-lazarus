// Copied by rs-lazarus from its std/src/java/util/LinkedList.ts into the Old School RuneScape (rev
// 188) client (built 2020-01-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import { AbstractSequentialList } from './AbstractSequentialList';
import { NoSuchElementException } from './NoSuchElementException';
import type { Queue } from './Queue';

// java.util.LinkedList
export class LinkedList<T = unknown> extends AbstractSequentialList<T> implements Queue<T> {
    // java.util.LinkedList.<init>()V
    // java.util.LinkedList.<init>(Ljava/util/Collection;)V
    constructor(collection?: Collection<T> | null) {
        super();
        if (collection !== undefined) {
            this.addAll(collection);
        }
    }

    // java.util.LinkedList.getFirst()Ljava/lang/Object;
    getFirst(): T | null {
        if (this.items.length === 0) {
            throw new NoSuchElementException();
        }
        return this.items[0];
    }

    // java.util.LinkedList.addLast(Ljava/lang/Object;)V
    addLast(value: T | null): void {
        this.add(value);
    }

    // java.util.LinkedList.removeFirst()Ljava/lang/Object;
    removeFirst(): T | null {
        return this.remove();
    }

    // java.util.LinkedList.pop()Ljava/lang/Object;
    pop(): T | null {
        return this.remove();
    }

    // java.util.LinkedList.offer(Ljava/lang/Object;)Z
    offer(value: T | null): boolean {
        return this.add(value);
    }

    // java.util.LinkedList.peek()Ljava/lang/Object;
    peek(): T | null {
        return this.items[0] ?? null;
    }

    // java.util.LinkedList.poll()Ljava/lang/Object;
    poll(): T | null {
        return this.pollFirst();
    }

    // java.util.LinkedList.pollFirst()Ljava/lang/Object;
    pollFirst(): T | null {
        if (this.items.length === 0) {
            return null;
        }
        this.version++;
        return this.items.shift()!;
    }

    // java.util.LinkedList.remove()Ljava/lang/Object;
    remove(): T | null {
        if (this.items.length === 0) {
            throw new NoSuchElementException();
        }
        return this.pollFirst();
    }
}

import { AbstractList } from './AbstractList';
import { NoSuchElementException } from './NoSuchElementException';
import type { Queue } from './Queue';

// java.util.LinkedList
export class LinkedList<T = unknown> extends AbstractList<T> implements Queue<T> {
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
        if (this.items.length === 0) return null;
        this.version++;
        return this.items.shift()!;
    }

    // java.util.LinkedList.remove()Ljava/lang/Object;
    remove(): T | null {
        if (this.items.length === 0) throw new NoSuchElementException();
        return this.pollFirst();
    }
}

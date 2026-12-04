import { ObjectOps, requireNonNull } from '../../jvm';
import { IllegalStateException } from '../lang/IllegalStateException';
import type { Collection } from './Collection';
import { ConcurrentModificationException } from './ConcurrentModificationException';
import type { List } from './List';
import type { ListIterator } from './ListIterator';
import { NoSuchElementException } from './NoSuchElementException';

// java.util.AbstractList
export abstract class AbstractList<T = unknown> implements List<T> {
    protected readonly items: Array<T | null> = [];
    protected version = 0;

    // java.util.AbstractCollection.size()I
    size(): number {
        return this.items.length;
    }

    // java.util.AbstractCollection.isEmpty()Z
    isEmpty(): boolean {
        return this.items.length === 0;
    }

    // java.util.AbstractList.get(I)Ljava/lang/Object;
    get(index: number): T | null {
        if (index < 0 || index >= this.items.length) throw new RangeError('IndexOutOfBoundsException');
        return this.items[index];
    }

    // java.util.AbstractCollection.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean {
        return this.items.some(item => value === item || (value != null && ObjectOps.equals(value, item)));
    }

    // java.util.AbstractList.add(Ljava/lang/Object;)Z
    add(value: T | null): boolean {
        this.items.push(value);
        this.version++;
        return true;
    }

    // java.util.AbstractCollection.addAll(Ljava/util/Collection;)Z
    addAll(collection: Collection<T> | null): boolean {
        const values = requireNonNull(requireNonNull(collection).toArray());
        for (const value of values) this.add(value);
        return values.length !== 0;
    }

    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null>;
    // java.util.AbstractCollection.toArray([Ljava/lang/Object;)[Ljava/lang/Object;
    toArray(dest: unknown[] | null): unknown[];
    // Implements the java.util.AbstractList.toArray overloads above.
    toArray(dest?: unknown[] | null): unknown[] {
        if (dest === undefined) return this.items.slice();
        if (requireNonNull(dest).length < this.items.length) return this.items.slice();
        const result = requireNonNull(dest);
        for (let i = 0; i < this.items.length; i++) result[i] = this.items[i];
        if (result.length > this.items.length) result[this.items.length] = null;
        return result;
    }

    // java.util.AbstractList.iterator()Ljava/util/Iterator;
    iterator(): ListIterator<T> {
        return this.listIterator();
    }

    // java.util.AbstractList.listIterator()Ljava/util/ListIterator;
    listIterator(): ListIterator<T> {
        let cursor = 0;
        let last = -1;
        let expected = this.version;
        const check = () => {
            if (this.version !== expected) throw new ConcurrentModificationException();
        };
        return {
            // java.util.Iterator.hasNext()Z
            hasNext: () => cursor !== this.items.length,
            // java.util.Iterator.next()Ljava/lang/Object;
            next: () => {
                check();
                if (cursor >= this.items.length) throw new NoSuchElementException();
                last = cursor++;
                return this.items[last];
            },
            // java.util.ListIterator.previous()Ljava/lang/Object;
            previous: () => {
                check();
                if (cursor <= 0) throw new NoSuchElementException();
                last = --cursor;
                return this.items[last];
            },
            // java.util.Iterator.remove()V
            remove: () => {
                check();
                if (last < 0) throw new IllegalStateException();
                this.items.splice(last, 1);
                if (last < cursor) cursor--;
                last = -1;
                expected = ++this.version;
            },
            // java.util.ListIterator.add(Ljava/lang/Object;)V
            add: value => {
                check();
                this.items.splice(cursor++, 0, value);
                last = -1;
                expected = ++this.version;
            },
        };
    }
}

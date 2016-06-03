// Copied by rs-lazarus from its std/src/java/util/AbstractList.ts into the Old School RuneScape
// (rev 115) client (built 2016-06-03), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { ObjectOps, requireNonNull } from '../../jvm';
import { IndexOutOfBoundsException } from '../lang/IndexOutOfBoundsException';
import { IllegalStateException } from '../lang/IllegalStateException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import type { Collection } from './Collection';
import { AbstractCollection } from './AbstractCollection';
import { ConcurrentModificationException } from './ConcurrentModificationException';
import type { List } from './List';
import type { ListIterator } from './ListIterator';
import { NoSuchElementException } from './NoSuchElementException';

// java.util.AbstractList
export abstract class AbstractList<T = unknown> extends AbstractCollection<T> implements List<T> {
    protected readonly items: Array<T | null> = [];
    protected version = 0;

    // java.util.AbstractList.subList(II)Ljava/util/List;
    subList(from: number, to: number): AbstractList<T> {
        const size = this.size();
        if (from < 0 || to > size) {
            throw new IndexOutOfBoundsException();
        }
        if (from > to) {
            throw new IllegalArgumentException();
        }
        return new SubList(this, from, to - from);
    }

    // java.util.AbstractList.modCount:I, including changes through another view.
    modificationCount(): number {
        return this.version;
    }

    // java.util.AbstractList.removeRange(II)V
    removeRange(from: number, to: number): void {
        this.items.splice(from, to - from);
        this.version++;
    }

    // java.util.AbstractList.clear()V
    clear(): void {
        this.items.length = 0;
        this.version++;
    }

    // java.util.AbstractList.set(ILjava/lang/Object;)Ljava/lang/Object;
    set(index: number, value: T | null): T | null {
        const old = this.get(index);
        this.items[index] = value;
        return old;
    }

    // java.util.AbstractList.add(ILjava/lang/Object;)V
    addAt(index: number, value: T | null): void {
        if (index < 0 || index > this.items.length) {
            throw new IndexOutOfBoundsException();
        }
        this.items.splice(index, 0, value);
        this.version++;
    }

    // java.util.AbstractList.remove(I)Ljava/lang/Object;
    removeAt(index: number): T | null {
        const old = this.get(index);
        this.items.splice(index, 1);
        this.version++;
        return old;
    }

    // java.util.AbstractList.remove(Ljava/lang/Object;)Z
    removeValue(value: unknown): boolean {
        const it = this.iterator();
        while (it.hasNext()) {
            const item = it.next();
            if (value === item || (value != null && ObjectOps.equals(value, item))) {
                it.remove();
                return true;
            }
        }
        return false;
    }

    // java.util.AbstractList.retainAll(Ljava/util/Collection;)Z
    retainAll(collection: Collection<unknown> | null): boolean {
        const values = requireNonNull(collection);
        const it = this.iterator();
        let changed = false;
        while (it.hasNext()) {
            const item = it.next();
            if (!values.contains(item)) {
                it.remove();
                changed = true;
            }
        }
        return changed;
    }

    // java.util.AbstractCollection.size()I
    size(): number {
        return this.items.length;
    }

    // java.util.AbstractCollection.isEmpty()Z
    override isEmpty(): boolean {
        return this.size() === 0;
    }

    // java.util.AbstractList.get(I)Ljava/lang/Object;
    get(index: number): T | null {
        if (index < 0 || index >= this.items.length) {
            throw new IndexOutOfBoundsException();
        }
        return this.items[index];
    }

    // java.util.AbstractCollection.contains(Ljava/lang/Object;)Z
    contains(value: unknown): boolean {
        return this.items.some(item => value === item || (value != null && ObjectOps.equals(value, item)));
    }

    // java.util.AbstractList.indexOf(Ljava/lang/Object;)I
    indexOf(value: unknown): number {
        const size = this.size();
        for (let i = 0; i < size; i++) {
            const item = this.get(i);
            if (value === null ? item === null : ObjectOps.equals(value, item)) {
                return i;
            }
        }
        return -1;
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
        for (const value of values) {
            this.add(value);
        }
        return values.length !== 0;
    }

    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    toArray(): Array<T | null>;

    // java.util.AbstractCollection.toArray([Ljava/lang/Object;)[Ljava/lang/Object;
    toArray(dest: unknown[] | null): unknown[];

    // Implements the java.util.AbstractList.toArray overloads above.
    toArray(dest?: unknown[] | null): unknown[] {
        if (dest === undefined) {
            return this.items.slice();
        }
        if (requireNonNull(dest).length < this.items.length) {
            return this.items.slice();
        }
        const result = requireNonNull(dest);
        for (let i = 0; i < this.items.length; i++) {
            result[i] = this.items[i];
        }
        if (result.length > this.items.length) {
            result[this.items.length] = null;
        }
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
        let expected = this.modificationCount();
        const check = () => {
            if (this.modificationCount() !== expected) {
                throw new ConcurrentModificationException();
            }
        };
        return {
            // java.util.Iterator.hasNext()Z
            hasNext: () => cursor !== this.size(),
            // java.util.Iterator.next()Ljava/lang/Object;
            next: () => {
                check();
                if (cursor >= this.size()) {
                    throw new NoSuchElementException();
                }
                last = cursor++;
                return this.get(last);
            },
            // java.util.ListIterator.previous()Ljava/lang/Object;
            previous: () => {
                check();
                if (cursor <= 0) {
                    throw new NoSuchElementException();
                }
                last = --cursor;
                return this.get(last);
            },
            // java.util.Iterator.remove()V
            remove: () => {
                check();
                if (last < 0) {
                    throw new IllegalStateException();
                }
                this.removeAt(last);
                if (last < cursor) {
                    cursor--;
                }
                last = -1;
                expected = this.modificationCount();
            },
            // java.util.ListIterator.add(Ljava/lang/Object;)V
            add: value => {
                check();
                this.addAt(cursor, value);
                cursor++;
                last = -1;
                expected = this.modificationCount();
            },
        };
    }
}

// java.util.SubList
class SubList<T> extends AbstractList<T> {
    // java.util.SubList.<init>(Ljava/util/AbstractList;II)V
    constructor(private readonly parent: AbstractList<T>, private readonly offset: number, private count: number) {
        super();
        this.version = parent.modificationCount();
    }

    // java.util.SubList.checkForComodification()V
    override modificationCount(): number {
        if (this.version !== this.parent.modificationCount()) {
            throw new ConcurrentModificationException();
        }
        return this.version;
    }

    // java.util.SubList.size()I
    override size(): number {
        this.modificationCount();
        return this.count;
    }

    // java.util.SubList.rangeCheck(I)V
    private index(index: number, end: boolean = false): number {
        if (index < 0 || index >= this.count + Number(end)) {
            throw new IndexOutOfBoundsException();
        }
        this.modificationCount();
        return this.offset + index;
    }

    // java.util.SubList.get(I)Ljava/lang/Object;
    override get(index: number): T | null {
        return this.parent.get(this.index(index));
    }

    // java.util.SubList.set(ILjava/lang/Object;)Ljava/lang/Object;
    override set(index: number, value: T | null): T | null {
        return this.parent.set(this.index(index), value);
    }

    // java.util.SubList.add(ILjava/lang/Object;)V
    override addAt(index: number, value: T | null): void {
        this.parent.addAt(this.index(index, true), value);
        this.count++;
        this.version = this.parent.modificationCount();
    }

    // java.util.AbstractList.add(Ljava/lang/Object;)Z
    override add(value: T | null): boolean {
        this.addAt(this.count, value);
        return true;
    }

    // java.util.SubList.remove(I)Ljava/lang/Object;
    override removeAt(index: number): T | null {
        const old = this.parent.removeAt(this.index(index));
        this.count--;
        this.version = this.parent.modificationCount();
        return old;
    }

    // java.util.SubList.removeRange(II)V
    override removeRange(from: number, to: number): void {
        this.parent.removeRange(this.index(from, true), this.index(to, true));
        this.count -= to - from;
        this.version = this.parent.modificationCount();
    }

    // java.util.AbstractList.clear()V
    override clear(): void {
        this.removeRange(0, this.count);
    }

    // java.util.AbstractCollection.contains(Ljava/lang/Object;)Z
    override contains(value: unknown): boolean {
        const count = this.size();
        for (let i = 0; i < count; i++) {
            const item = this.parent.get(this.offset + i);
            if (value === item || (value != null && ObjectOps.equals(value, item))) {
                return true;
            }
        }
        return false;
    }

    // java.util.AbstractCollection.toArray()[Ljava/lang/Object;
    override toArray(): Array<T | null>;
    // java.util.AbstractCollection.toArray([Ljava/lang/Object;)[Ljava/lang/Object;
    override toArray(dest: unknown[] | null): unknown[];
    override toArray(dest?: unknown[] | null): unknown[] {
        const size = this.size();
        const result = dest !== undefined && requireNonNull(dest).length >= size ? dest! : new Array(size);
        for (let i = 0; i < size; i++) {
            result[i] = this.parent.get(this.offset + i);
        }
        if (result.length > size) {
            result[size] = null;
        }
        return result;
    }
}

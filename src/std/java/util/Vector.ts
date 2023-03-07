// Copied by rs-lazarus from its std/src/java/util/Vector.ts into the Old School RuneScape (rev 212)
// client (built 2023-03-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Class } from '../lang/Class';
import { ObjectOps } from '../../jvm';
import { AbstractList } from './AbstractList';
import type { Enumeration } from './Enumeration';
import { NoSuchElementException } from './NoSuchElementException';

// java.util.Vector
export class Vector<T = unknown> extends AbstractList<T> {
    // java.util.Vector.<init>()V
    // java.util.Vector.<init>(I)V
    constructor(_initialCapacity?: number) {
        super();
    }

    // java.util.Vector.setElementAt(Ljava/lang/Object;I)V
    setElementAt(value: T | null, index: number): void {
        this.set(index, value);
    }

    // java.util.Vector.lastElement()Ljava/lang/Object;
    lastElement(): T | null {
        if (!this.size()) {
            throw new NoSuchElementException();
        }
        return this.get(this.size() - 1);
    }

    // java.util.Vector.isEmpty()Z
    override isEmpty(): boolean {
        return this.items.length === 0;
    }

    // java.util.Vector.insertElementAt(Ljava/lang/Object;I)V
    insertElementAt(value: T | null, index: number): void {
        if (index < 0 || index > this.items.length) {
            throw new RangeError('ArrayIndexOutOfBoundsException');
        }
        this.items.splice(index, 0, value);
        this.version++;
    }

    // java.util.Vector.removeElement(Ljava/lang/Object;)Z
    removeElement(value: unknown): boolean {
        const i = this.items.findIndex(e => e === value || (value != null && ObjectOps.equals(value, e)));
        if (i < 0) {
            return false;
        }
        this.items.splice(i, 1);
        this.version++;
        return true;
    }

    // java.util.Vector.size()I
    override size(): number {
        return this.items.length | 0;
    }

    // java.util.Vector.elementAt(I)Ljava/lang/Object;
    elementAt(index: number): T | null {
        return this.items[index | 0] ?? null;
    }

    // java.util.Vector.addElement(Ljava/lang/Object;)V
    addElement(obj: T | null): void {
        this.add(obj);
    }

    // java.util.Vector.elements()Ljava/util/Enumeration;
    elements(): Enumeration<T> {
        let i = 0;
        return {
            // java.util.Enumeration.hasMoreElements()Z
            hasMoreElements: () => i < this.items.length,
            // java.util.Enumeration.nextElement()Ljava/lang/Object;
            nextElement: () => {
                if (i >= this.items.length) {
                    throw new NoSuchElementException();
                }
                return this.items[i++];
            },
        };
    }

    // java.util.Vector.get(I)Ljava/lang/Object;
    override get(index: number): T | null {
        return this.items[index | 0] ?? null;
    }
}

Class.registerFieldHook('java.lang.ClassLoader', 'nativeLibraries', () => new Vector());

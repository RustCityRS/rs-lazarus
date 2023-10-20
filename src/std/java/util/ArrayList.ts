// Copied by rs-lazarus from its std/src/java/util/ArrayList.ts into the Old School RuneScape (rev
// 218) client (built 2023-10-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Collection } from './Collection';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { AbstractList } from './AbstractList';

// java.util.ArrayList
export class ArrayList<T = unknown> extends AbstractList<T> {
    // java.util.ArrayList.<init>()V
    // java.util.ArrayList.<init>(I)V
    // java.util.ArrayList.<init>(Ljava/util/Collection;)V
    constructor(capacity: number | Collection<T> | null = 10) {
        super();
        if (typeof capacity !== 'number') {
            this.addAll(capacity);
            return;
        }
        if (capacity < 0) {
            throw new IllegalArgumentException('Negative capacity');
        }
    }

    // java.util.ArrayList.ensureCapacity(I)V
    ensureCapacity(_capacity: number): void {
        /* JS arrays manage their own capacity. */
    }
}

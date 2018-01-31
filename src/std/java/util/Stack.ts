// Copied by rs-lazarus from its std/src/java/util/Stack.ts into the RuneScape 3 (rev 889) client
// (built 2018-01-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { EmptyStackException } from './EmptyStackException';
import { Vector } from './Vector';

// java.util.Stack
export class Stack<T = unknown> extends Vector<T> {
    // java.util.Stack.push(Ljava/lang/Object;)Ljava/lang/Object;
    push(value: T | null): T | null {
        this.addElement(value);
        return value;
    }

    // java.util.Stack.pop()Ljava/lang/Object;
    pop(): T | null {
        if (this.isEmpty()) {
            throw new EmptyStackException();
        }
        this.version++;
        return this.items.pop()!;
    }
}

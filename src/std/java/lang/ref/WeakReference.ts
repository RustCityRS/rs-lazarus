// Copied by rs-lazarus from its std/src/java/lang/ref/WeakReference.ts into the RuneScape 2 (rev
// 667) client (built 2011-09-29), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Reference } from './Reference';
import type { ReferenceQueue } from './ReferenceQueue';

const HAS_WEAK_REF = typeof WeakRef === 'function';

function isWeakRefTarget(val: unknown): val is object {
    return (typeof val === 'object' && val !== null) || typeof val === 'function';
}

// java.lang.ref.WeakReference
export class WeakReference extends Reference {
    private weakRef: WeakRef<object> | null = null;
    private fallbackRef: unknown = null;

    // java.lang.ref.WeakReference.<init>(Ljava/lang/Object;Ljava/lang/ref/ReferenceQueue;)V
    constructor(referent: unknown = null, queue?: ReferenceQueue | null) {
        super();
        this.$jdkInit(referent, queue);
    }

    // Called as `super.<init>(referent, queue)` by decompiled subclasses built through factories.
    // java.lang.ref.WeakReference.<init>(Ljava/lang/Object;)V
    // java.lang.ref.WeakReference.<init>(Ljava/lang/Object;Ljava/lang/ref/ReferenceQueue;)V
    $jdkInit(referent: unknown = null, _queue?: ReferenceQueue | null): void {
        this.weakRef = null;
        this.fallbackRef = null;
        if (referent === null || referent === undefined) {
            return;
        }
        if (HAS_WEAK_REF && isWeakRefTarget(referent)) {
            this.weakRef = new WeakRef(referent);
        } else {
            this.fallbackRef = referent;
        }
    }

    // java.lang.ref.WeakReference.get()Ljava/lang/Object;
    override get(): unknown {
        if (this.weakRef !== null) {
            const deref = this.weakRef.deref();
            if (deref !== undefined) {
                return deref;
            }
            this.weakRef = null;
            return null;
        }
        return this.fallbackRef;
    }

    // java.lang.ref.WeakReference.clear()V
    override clear(): void {
        this.weakRef = null;
        this.fallbackRef = null;
    }
}

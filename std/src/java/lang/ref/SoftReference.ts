import { Reference } from './Reference';
import type { ReferenceQueue } from './ReferenceQueue';

const MAX_SOFT_REF_PINS = 4096;
const softRefPins = new Map<SoftReference, object>();
const HAS_WEAK_REF = typeof WeakRef === 'function';

function isWeakRefTarget(val: unknown): val is object {
    return (typeof val === 'object' && val !== null) || typeof val === 'function';
}

function pinSoftRef(holder: SoftReference, target: object): void {
    if (softRefPins.has(holder)) {
        softRefPins.delete(holder);
    }
    softRefPins.set(holder, target);
    while (softRefPins.size > MAX_SOFT_REF_PINS) {
        const oldest = softRefPins.keys().next();
        if (oldest.done) break;
        softRefPins.delete(oldest.value);
    }
}

// java.lang.ref.SoftReference
// Backed by JS WeakRef + a bounded 4096-entry LRU strong-pin map so hot cache entries stay alive
// across minor GCs without thrashing while cold/evicted entries can be collected.
export class SoftReference extends Reference {
    private weakRef: WeakRef<object> | null = null;
    private fallbackRef: unknown = null;

    // java.lang.ref.SoftReference.<init>(Ljava/lang/Object;Ljava/lang/ref/ReferenceQueue;)V
    constructor(referent: unknown = null, _queue?: ReferenceQueue | null) {
        super();
        if (referent === null || referent === undefined) {
            return;
        }
        if (HAS_WEAK_REF && isWeakRefTarget(referent)) {
            this.weakRef = new WeakRef(referent);
            pinSoftRef(this, referent);
        } else {
            this.fallbackRef = referent;
        }
    }

    // java.lang.ref.SoftReference.get()Ljava/lang/Object;
    override get(): unknown {
        if (this.weakRef !== null) {
            const pinned = softRefPins.get(this);
            if (pinned !== undefined) {
                pinSoftRef(this, pinned);
                return pinned;
            }
            const deref = this.weakRef.deref();
            if (deref !== undefined) {
                pinSoftRef(this, deref);
                return deref;
            }
            this.weakRef = null;
            return null;
        }
        return this.fallbackRef;
    }

    // java.lang.ref.SoftReference.clear()V
    override clear(): void {
        softRefPins.delete(this);
        this.weakRef = null;
        this.fallbackRef = null;
    }

    // Releases strong host references retained for java.lang.ref.SoftReference.
    static trimPinned(fraction = 0.5): void {
        const toDrop = Math.floor(softRefPins.size * Math.max(0, Math.min(1, fraction)));
        if (toDrop <= 0) {
            return;
        }
        let dropped = 0;
        for (const key of softRefPins.keys()) {
            softRefPins.delete(key);
            if (++dropped >= toDrop) {
                break;
            }
        }
    }
}

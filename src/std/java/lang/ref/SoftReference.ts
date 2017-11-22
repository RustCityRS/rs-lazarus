// Copied by rs-lazarus from its std/src/java/lang/ref/SoftReference.ts into the Old School
// RuneScape (rev 160) client (built 2017-11-22), decompiled to TypeScript on 2026-12-17. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Reference } from './Reference';
import type { ReferenceQueue } from './ReferenceQueue';

const MAX_SOFT_REF_PINS = 4096;
const HAS_WEAK_REF = typeof WeakRef === 'function';

interface SoftPin {
    holder: SoftReference;
    target: object;
    older: SoftPin | null;
    newer: SoftPin | null;
}

const softRefPins = new Map<SoftReference, SoftPin>();
let oldest: SoftPin | null = null;
let newest: SoftPin | null = null;

function isWeakRefTarget(val: unknown): val is object {
    return (typeof val === 'object' && val !== null) || typeof val === 'function';
}

// For the WasmGC build's own SoftReference (std/tools/wasm/runtime/java/lang/ref): its front end
// turns calls of these into imports that take the module's references as they are (no JS mirror
// in between), so a WeakRef holds the object itself. Kept here so they are vendored with this.

/** A WeakRef to `target`, or null when nothing can be one (a string, a number, null). */
export function weakRefTo(target: unknown): unknown {
    return isWeakRefTarget(target) ? new WeakRef(target) : null;
}

/** What `ref` (from weakRefTo) still holds, or null once it was collected. */
export function derefWeak(ref: unknown): unknown {
    return ref === null ? null : ((ref as WeakRef<object>).deref() ?? null);
}

function unlink(pin: SoftPin): void {
    if (pin.older === null) {
        oldest = pin.newer;
    } else {
        pin.older.newer = pin.newer;
    }
    if (pin.newer === null) {
        newest = pin.older;
    } else {
        pin.newer.older = pin.older;
    }
}

function append(pin: SoftPin): void {
    pin.older = newest;
    pin.newer = null;
    if (newest === null) {
        oldest = pin;
    } else {
        newest.newer = pin;
    }
    newest = pin;
}

function unpin(pin: SoftPin): void {
    unlink(pin);
    softRefPins.delete(pin.holder);
}

function pinSoftRef(holder: SoftReference, target: object): void {
    if (softRefPins.size === MAX_SOFT_REF_PINS && oldest !== null) {
        unpin(oldest);
    }
    const pin: SoftPin = { holder, target, older: null, newer: null };
    softRefPins.set(holder, pin);
    append(pin);
}

// java.lang.ref.SoftReference
// Keep the most recently used targets alive across minor GCs. Hits move a list entry in place,
// so updating recency does not delete and reinsert a key in the pin table on every get().
export class SoftReference extends Reference {
    private weakRef: WeakRef<object> | null = null;
    private fallbackRef: unknown = null;

    // java.lang.ref.SoftReference.<init>(Ljava/lang/Object;)V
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
            const pin = softRefPins.get(this);
            if (pin !== undefined) {
                if (pin !== newest) {
                    unlink(pin);
                    append(pin);
                }
                return pin.target;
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
        const pin = softRefPins.get(this);
        if (pin !== undefined) {
            unpin(pin);
        }
        this.weakRef = null;
        this.fallbackRef = null;
    }

    /** Also trimmed with these: a WasmGC module's own SoftReference pins (its trimPinned). */
    static readonly trimHooks: Array<(fraction: number) => void> = [];

    // Releases strong host references retained for java.lang.ref.SoftReference.
    static trimPinned(fraction = 0.5): void {
        for (const hook of SoftReference.trimHooks) {
            hook(fraction);
        }
        const toDrop = Math.floor(softRefPins.size * Math.max(0, Math.min(1, fraction)));
        if (toDrop <= 0) {
            return;
        }
        let dropped = 0;
        while (oldest !== null) {
            unpin(oldest);
            if (++dropped >= toDrop) {
                break;
            }
        }
    }
}

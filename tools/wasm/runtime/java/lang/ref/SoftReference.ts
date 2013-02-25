// java.lang.ref.SoftReference for the WasmGC build: std's (std/src/java/lang/ref/SoftReference.ts),
// compiled into the module in its place, so get() is no call out to JavaScript (the client's
// caches call it on every entry they clean, ~200k times a second in-game).
//
// The front end compiles each file under tools/wasm/runtime as client code at src/$wasm/<path>
// (so imports are relative to there), and every use of the std class it shadows becomes a use of
// this one: its constructor and methods must keep std's signatures.
//
// As std's: the referent is held weakly (a JS WeakRef), and the most recently used are also held
// strongly ("pinned"), the oldest unpinned first. A referent no WeakRef can hold (a string) is held
// for good. Unlike std's 4096 pins, up to 65536, let go of under memory pressure (as Java clears
// soft references): the client's caches get() every soft entry on each clean, and with more
// entries than pins each get() unpinned one and dereferenced another, a call out each.

import type { int } from '../../../../std/jvm';
import { derefWeak, weakRefTo } from '../../../../std/java/lang/ref/SoftReference';
import type { ReferenceQueue } from '../../../../std/java/lang/ref/ReferenceQueue';
import { memory_pressure } from '../../../$native';

export class SoftReference {
    private static oldest: SoftReference | null = null;
    private static newest: SoftReference | null = null;
    private static pins: int = 0;
    /** Pins made since the memory was last looked at. */
    private static sinceCheck: int = 0;

    /** The referent while pinned, or for good when no WeakRef holds it; null otherwise. */
    private target: unknown = null;
    /** A WeakRef to the referent, null when there is none or it was cleared. */
    private weak: unknown = null;
    private pinned: boolean = false;
    private older: SoftReference | null = null;
    private newer: SoftReference | null = null;

    // java.lang.ref.SoftReference.<init>(Ljava/lang/Object;)V
    // java.lang.ref.SoftReference.<init>(Ljava/lang/Object;Ljava/lang/ref/ReferenceQueue;)V
    constructor(referent: unknown = null, _queue?: ReferenceQueue | null) {
        if (referent === null) {
            return;
        }
        this.target = referent;
        this.weak = weakRefTo(referent);
        if (this.weak !== null) {
            this.pin();
        }
    }

    // java.lang.ref.SoftReference.get()Ljava/lang/Object;
    get(): unknown {
        if (this.pinned) {
            if (SoftReference.newest !== this) {
                this.unlink();
                this.append();
            }
            return this.target;
        }
        if (this.weak === null) {
            return this.target;
        }
        const deref = derefWeak(this.weak);
        if (deref !== null) {
            this.target = deref;
            this.pin();
            return deref;
        }
        this.weak = null;
        return null;
    }

    // java.lang.ref.SoftReference.clear()V
    clear(): void {
        if (this.pinned) {
            this.unpin();
        }
        this.weak = null;
        this.target = null;
    }

    // java.lang.ref.Reference.enqueue()Z
    enqueue(): boolean {
        return false;
    }

    // java.lang.ref.Reference.isEnqueued()Z
    isEnqueued(): boolean {
        return false;
    }

    /** Releases the strong references to the oldest `fraction` of the pinned referents (java.lang.Runtime.gc()). */
    static trimPinned(fraction: number): void {
        let drop: int = Math.floor(SoftReference.pins * Math.max(0, Math.min(1, fraction))) | 0;
        while (drop > 0 && SoftReference.oldest !== null) {
            SoftReference.oldest.unpin();
            drop = (drop - 1) | 0;
        }
    }

    private pin(): void {
        if (SoftReference.pins >= 65536 && SoftReference.oldest !== null) {
            SoftReference.oldest.unpin();
        }
        this.pinned = true;
        SoftReference.pins = (SoftReference.pins + 1) | 0;
        this.append();
        // every 1024 pins: under memory pressure, let go of the oldest (this one is the newest)
        SoftReference.sinceCheck = (SoftReference.sinceCheck + 1) | 0;
        if (SoftReference.sinceCheck >= 1024) {
            SoftReference.sinceCheck = 0;
            const fraction = memory_pressure();
            if (fraction > 0) {
                SoftReference.trimPinned(fraction);
            }
        }
    }

    private unpin(): void {
        this.unlink();
        this.pinned = false;
        this.target = null;
        SoftReference.pins = (SoftReference.pins - 1) | 0;
    }

    private unlink(): void {
        if (this.older === null) {
            SoftReference.oldest = this.newer;
        } else {
            this.older.newer = this.newer;
        }
        if (this.newer === null) {
            SoftReference.newest = this.older;
        } else {
            this.newer.older = this.older;
        }
        this.older = null;
        this.newer = null;
    }

    private append(): void {
        this.older = SoftReference.newest;
        this.newer = null;
        if (SoftReference.newest === null) {
            SoftReference.oldest = this;
        } else {
            SoftReference.newest.newer = this;
        }
        SoftReference.newest = this;
    }
}

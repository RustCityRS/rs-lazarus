import { StringOps } from './string';
import { requireNonNull } from './arrays';
import { Class } from '../java/lang/Class';
import { backgroundCheckpoint, resetTimeSlice } from './thread-scheduler';

interface MonitorLock {
    owner: number;
    depth: number;
    waiters: Array<{ fiber: number; resolve: () => void }>;
}

const monitorWaiters = new WeakMap<object, Array<() => void>>();
const monitorLocks = new WeakMap<object, MonitorLock>();
const identityHashes = new WeakMap<object, number>();
let nextIdentityHash = 1;
let currentFiber = 0;
let nextFiberId = 1;
/** calls started without waiting (`ObjectOps.detach`) since the current task began */
let detachedThisTask = 0;

function releaseMonitorLock(lock: MonitorLock): void {
    const next = lock.waiters.shift();
    if (next) {
        lock.owner = next.fiber;
        lock.depth = 1;
        next.resolve();
    } else {
        lock.owner = 0;
        lock.depth = 0;
    }
}

/** JVM monitorenter after any scheduler checkpoint. Only a conflicting owner makes the fiber wait. */
function acquireMonitor(target: unknown, fiber: number): void | Promise<void> {
    if (target !== null && typeof target === 'object') {
        const lock = monitorLocks.get(target);
        if (lock === undefined) {
            monitorLocks.set(target, { owner: fiber, depth: 1, waiters: [] });
        } else if (lock.owner === 0 || lock.owner === fiber) {
            lock.owner = fiber;
            lock.depth++;
        } else {
            return new Promise<void>(resolve => {
                lock.waiters.push({ fiber, resolve });
            }).then(() => {
                currentFiber = fiber;
            });
        }
    }
    currentFiber = fiber;
}

function identityHashCode(obj: object): number {
    let h = identityHashes.get(obj);
    if (h === undefined) {
        h = nextIdentityHash;
        nextIdentityHash = (nextIdentityHash + 1) | 0;
        identityHashes.set(obj, h);
    }
    return h;
}

type FieldBag = Record<string, unknown>;

/**
 * How a collected object's `finalize()` runs: on its detached field bag directly (`fn`), or on a
 * stand-in built from its prototype over that bag (`proto`), for finalizers that use `this` itself
 * (`NativeFinalizerQueue.enqueue(this)` then a native `dispose` reading `nativeid` from it).
 */
type Finalization = { fn: (this: FieldBag) => void } | { proto: object };

const finalizerRegistry =
    typeof FinalizationRegistry === 'function'
        ? new FinalizationRegistry<{ state: FieldBag; how: Finalization }>(({ state, how }) => {
              try {
                  if ('fn' in how) {
                      how.fn.call(state);
                  } else {
                      const standIn = Object.create(how.proto) as { finalize(): unknown };
                      Object.defineProperty(standIn, '$fin', { value: state });
                      standIn.finalize();
                  }
              } catch (err) {
                  console.error('[lazarus] Finalizer error:', err);
              }
          })
        : null;

/** Each tracked bag's finalization, so `clone()` can give a copy its own bag and registration. */
const finalizations = new WeakMap<FieldBag, Finalization>();

function registerFinalization(target: object, state: FieldBag, how: Finalization): void {
    finalizations.set(state, how);
    finalizerRegistry?.register(target, { state, how });
}

/** Accessors on `owner` keeping `key` in each instance's `$fin` bag. */
function defineBagAccessor(owner: object, key: string): void {
    Object.defineProperty(owner, key, {
        get(this: { $fin?: FieldBag }) {
            return this.$fin?.[key];
        },
        set(this: { $fin?: FieldBag }, v: unknown) {
            if (this.$fin !== undefined) {
                this.$fin[key] = v;
            } else {
                // Still being constructed, before its bag exists.
                Object.defineProperty(this, key, { value: v, writable: true, enumerable: true, configurable: true });
            }
        },
        configurable: true,
    });
}

// java.lang.Object
export const ObjectOps = {
    // java.lang.System.identityHashCode(Ljava/lang/Object;)I
    identityHashCode(value: unknown): number {
        if (value == null) return 0;
        if (typeof value === 'object' || typeof value === 'function') return identityHashCode(value);
        return ObjectOps.hashCode(value);
    },
    // java.lang.Object.equals(Ljava/lang/Object;)Z
    equals(a: unknown, b: unknown): boolean {
        const nonNull = requireNonNull(a);
        if (typeof nonNull === 'string') return nonNull === b;
        if (
            typeof nonNull === 'object' &&
            nonNull !== null &&
            'equals' in nonNull &&
            typeof (nonNull as { equals?: unknown }).equals === 'function'
        ) {
            return Boolean((nonNull as { equals(other: unknown): boolean }).equals(b));
        }
        return nonNull === b;
    },

    // java.lang.Object.hashCode()I
    hashCode(a: unknown): number {
        const nonNull = requireNonNull(a);
        if (typeof nonNull === 'string') return StringOps.hashCode(nonNull);
        if (typeof nonNull === 'object' && nonNull !== null) {
            if (
                'hashCode' in nonNull &&
                typeof (nonNull as { hashCode?: unknown }).hashCode === 'function'
            ) {
                return ((nonNull as { hashCode(): number }).hashCode()) | 0;
            }
            return identityHashCode(nonNull);
        }
        return 0;
    },

    // java.lang.Object.toString()Ljava/lang/String; as `super.toString()` runs it
    identityToString(a: unknown): string {
        const nonNull = requireNonNull(a);
        if (typeof nonNull === 'string') return nonNull;
        const name = (nonNull as { constructor?: { name?: string } }).constructor?.name ?? 'Object';
        return `${name}@${(ObjectOps.identityHashCode(nonNull) >>> 0).toString(16)}`;
    },

    // java.lang.Object.toString()Ljava/lang/String;
    toString(a: unknown): string {
        const nonNull = requireNonNull(a);
        if (typeof nonNull === 'string') return nonNull;
        if (typeof nonNull === 'object' && nonNull !== null) {
            const customToString = (nonNull as { toString?: unknown }).toString;
            if (typeof customToString === 'function' && customToString !== Object.prototype.toString) {
                return String((nonNull as { toString(): string }).toString());
            }
            const name = nonNull.constructor?.name ?? 'Object';
            return `${name}@${(identityHashCode(nonNull) >>> 0).toString(16)}`;
        }
        return String(nonNull);
    },

    // java.lang.Object.clone()Ljava/lang/Object;
    clone(a: unknown): unknown {
        const nonNull = requireNonNull(a);
        if (nonNull instanceof Int8Array) return new Int8Array(nonNull);
        if (nonNull instanceof Uint8Array) return new Uint8Array(nonNull);
        if (nonNull instanceof Int16Array) return new Int16Array(nonNull);
        if (nonNull instanceof Uint16Array) return new Uint16Array(nonNull);
        if (nonNull instanceof Int32Array) return new Int32Array(nonNull);
        if (nonNull instanceof BigInt64Array) return new BigInt64Array(nonNull);
        if (nonNull instanceof Float32Array) return new Float32Array(nonNull);
        if (nonNull instanceof Float64Array) return new Float64Array(nonNull);
        if (Array.isArray(nonNull)) return nonNull.slice();
        if (typeof nonNull === 'object' && nonNull !== null) {
            if (
                'clone' in nonNull &&
                typeof (nonNull as { clone?: unknown }).clone === 'function'
            ) {
                return (nonNull as { clone(): unknown }).clone();
            }
            return ObjectOps.shallowClone(nonNull);
        }
        return nonNull;
    },

    // java.lang.Object.clone()Ljava/lang/Object; as `super.clone()` runs it: a field-by-field
    // copy, never the receiver's own override.
    shallowClone(a: unknown): unknown {
        const nonNull = requireNonNull(a);
        if (ArrayBuffer.isView(nonNull) || Array.isArray(nonNull)) return ObjectOps.clone(nonNull);
        if (typeof nonNull === 'object' && nonNull !== null) {
            const copy = Object.assign(Object.create(Object.getPrototypeOf(nonNull) as object), nonNull) as {
                $fin?: FieldBag;
            };
            const bag = (nonNull as { $fin?: FieldBag }).$fin;
            const how = bag !== undefined ? finalizations.get(bag) : undefined;
            if (bag !== undefined && how !== undefined) {
                // A field bag is per object: the copy gets its own, finalized on its own.
                const own = { ...bag };
                Object.defineProperty(copy, '$fin', { value: own, enumerable: true });
                registerFinalization(copy, own, how);
            }
            return copy;
        }
        return nonNull;
    },

    allocFiber(): number {
        return nextFiberId++;
    },

    fiber(): number {
        if (currentFiber === 0) {
            currentFiber = nextFiberId++;
        }
        return currentFiber;
    },

    setFiber(fiberId: number): void {
        currentFiber = fiberId;
    },

    /**
     * A call that a method marked `sync` in the mapping starts without waiting for: it carries on
     * in the background, and if it fails the failure is reported rather than lost.
     */
    detach(value: unknown): void {
        if (value instanceof Promise) {
            value.catch((e: unknown) => console.error('[lazarus] a call started without waiting failed:', e));
        }
        // A wait in a loop (`while (busy) sleep(1)`) never ends here, since nothing else runs until
        // this task does: report it instead of freezing the page.
        if (detachedThisTask++ === 0) {
            setTimeout(() => {
                detachedThisTask = 0;
            }, 0);
        }
        if (detachedThisTask > 10000) {
            detachedThisTask = 0;
            throw new Error(
                'A method marked sync in the mapping keeps waiting in a loop; it cannot block there',
            );
        }
    },

    useFiber<T>(fiberId: number, value: T): T {
        currentFiber = fiberId;
        return value;
    },

    /** JVM monitorenter. An uncontended monitor is acquired in the calling Java frame. */
    enterMonitor(a: unknown, fiberId?: number): void | Promise<void> {
        const target = requireNonNull(a);
        const fiber = fiberId || ObjectOps.fiber();
        const pause = backgroundCheckpoint(fiber);
        if (pause) {
            return pause.then(() => acquireMonitor(target, fiber));
        }
        return acquireMonitor(target, fiber);
    },

    /** Promise-returning monitorenter used by previously generated clients. */
    async monitorEnter(a: unknown, fiberId?: number): Promise<void> {
        return ObjectOps.enterMonitor(a, fiberId);
    },

    monitorExit(a: unknown, fiberId?: number): void {
        const target = requireNonNull(a);
        if (typeof target !== 'object' || target === null) return;
        const lock = monitorLocks.get(target);
        if (!lock || lock.owner === 0) return;
        if (fiberId !== undefined && fiberId !== 0 && lock.owner !== fiberId) return;
        lock.depth--;
        if (lock.depth <= 0) {
            releaseMonitorLock(lock);
        }
    },

    // java.lang.Object.wait()V
    // java.lang.Object.wait(J)V
    async wait(a: unknown, timeoutMs?: bigint, fiberId?: number): Promise<void> {
        const target = requireNonNull(a);
        const f = fiberId !== undefined && fiberId !== 0 ? fiberId : ObjectOps.fiber();
        resetTimeSlice(f);
        if (typeof target !== 'object' || target === null) {
            currentFiber = f;
            return;
        }
        const lock = monitorLocks.get(target);
        let savedDepth = 0;
        if (lock !== undefined && lock.owner === f && lock.depth > 0) {
            savedDepth = lock.depth;
            releaseMonitorLock(lock);
        }
        let queue = monitorWaiters.get(target);
        if (queue === undefined) {
            queue = [];
            monitorWaiters.set(target, queue);
        }
        try {
            await new Promise<void>((resolve) => {
                let done = false;
                const wake = () => {
                    if (done) return;
                    done = true;
                    resolve();
                };
                queue.push(wake);
                if (timeoutMs !== undefined && timeoutMs > 0n) {
                    setTimeout(() => {
                        const idx = queue.indexOf(wake);
                        if (idx !== -1) queue.splice(idx, 1);
                        wake();
                    }, Number(timeoutMs));
                }
            });
        } finally {
            if (savedDepth > 0) {
                await ObjectOps.monitorEnter(target, f);
                const reacquired = monitorLocks.get(target);
                if (reacquired !== undefined && reacquired.owner === f) {
                    reacquired.depth = savedDepth;
                }
            }
            currentFiber = f;
        }
    },

    /**
     * `Object.wait()` in a method the mapping marks `sync` (a `sync` row): such a method cannot
     * suspend. It is listed because its wait cannot happen in the browser, so reaching one is a
     * bug in the list, reported here instead of hanging or losing a later `notify`.
     */
    // java.lang.Object.wait when the calling method has a sync mapping.
    waitInSync(a: unknown): never {
        requireNonNull(a);
        throw new Error('Object.wait() reached in a method marked sync in the mapping; it cannot block there');
    },

    // java.lang.Object.notify()V
    notify(a: unknown): void {
        const target = requireNonNull(a);
        if (typeof target !== 'object' || target === null) return;
        const queue = monitorWaiters.get(target);
        if (queue && queue.length > 0) {
            const wake = queue.shift();
            wake?.();
        }
    },

    // java.lang.Object.notifyAll()V
    notifyAll(a: unknown): void {
        const target = requireNonNull(a);
        if (typeof target !== 'object' || target === null) return;
        const queue = monitorWaiters.get(target);
        if (queue) {
            while (queue.length > 0) {
                queue.shift()?.();
            }
        }
    },

    // java.lang.Object.getClass()Ljava/lang/Class;
    getClass(a: unknown): Class {
        const target = requireNonNull(a);
        if (typeof target === 'string') {
            return Class.literal('java.lang.String');
        }
        return typeof target === 'object' && target !== null ? Class.of(target) : Class.literal(typeof target);
    },

    // java.lang.Object.finalize()V
    finalize(_a: unknown): void {},

    /**
     * Registers a Java `finalize()V` callback with JS `FinalizationRegistry` using a detached
     * field-state bag (`state`) so the held value never retains `target` while staying live-synced.
     */
    trackFinalizer<T extends Record<string, unknown>>(
        target: object,
        state: T,
        fn: (this: T) => void,
    ): T {
        registerFinalization(target, state, { fn: fn as (this: FieldBag) => void });
        return state;
    },

    /**
     * For a `finalize()V` that uses `this` itself: every field of the object lives in `state`, so
     * once it is collected a stand-in with its prototype over the same bag can run `finalize()`.
     * `owner` is the prototype of the class declaring `finalize()`; fields its superclasses'
     * initializers already put on `target` move into the bag behind accessors there.
     */
    trackFinalizerStandIn<T extends FieldBag>(target: object, state: T, owner: object): T {
        const fields = target as FieldBag;
        for (const key of Object.keys(fields)) {
            (state as FieldBag)[key] = fields[key];
            delete fields[key];
            if (!Object.prototype.hasOwnProperty.call(owner, key)) {
                defineBagAccessor(owner, key);
            }
        }
        registerFinalization(target, state, { proto: Object.getPrototypeOf(target) as object });
        return state;
    },
};

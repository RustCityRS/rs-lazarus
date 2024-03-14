// Copied by rs-lazarus from its std/src/jvm/suspension.ts into the Old School RuneScape (rev 221)
// client (built 2024-03-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ObjectOps } from './object';

const enum ResumeAction {
    Next,
    Throw,
}

/** A JVM call in a maybe_async method, including native bindings that may finish immediately. */
export function* suspendOn<T>(value: T | Promise<T>): Generator<Promise<unknown>, T, unknown> {
    if (value instanceof Promise) return (yield value) as T;
    return value;
}

/** Execute a mapped JVM method on its caller's fiber until it returns or reaches a blocking call. */
export function runWithSuspension<T>(body: Generator<Promise<unknown>, T, unknown>): T | Promise<T> {
    const fiber = ObjectOps.fiber();
    try {
        const first = body.next();
        return first.done ? first.value : resume(body, first.value, fiber);
    } catch (error) {
        return Promise.reject(error);
    }
}

/** Resume a suspended JVM frame on its original fiber, including its exception and finally handlers. */
async function resume<T>(body: Generator<Promise<unknown>, T, unknown>, pending: Promise<unknown>, fiber: number): Promise<T> {
    for (;;) {
        let input: unknown;
        let action = ResumeAction.Next;
        try {
            input = await pending;
        } catch (error) {
            input = error;
            action = ResumeAction.Throw;
        }
        ObjectOps.setFiber(fiber);
        const step = action === ResumeAction.Next ? body.next(input) : body.throw(input);
        if (step.done) return step.value;
        pending = step.value;
    }
}

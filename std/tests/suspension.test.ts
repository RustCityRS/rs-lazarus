import { expect, test } from 'bun:test';
import { ObjectOps, runWithSuspension, suspendOn } from '../src/jvm';

test('recursive JVM frames with immediate results finish in the same JS turn', () => {
    function* visit(depth: number): Generator<Promise<unknown>, number, unknown> {
        if (depth === 0) return yield* suspendOn(1);
        const child = runWithSuspension(visit(depth - 1));
        return 1 + (child instanceof Promise ? yield* suspendOn(child) : child);
    }
    expect(runWithSuspension(visit(16))).toBe(17);
});

test('interleaved JVM frames resume in order on the fiber that started each frame', async () => {
    const originalFiber = ObjectOps.fiber();
    const a = ObjectOps.allocFiber();
    const b = ObjectOps.allocFiber();
    const events: number[] = [];
    function* frame(first: Promise<number>, second: Promise<number>) {
        events.push(ObjectOps.fiber());
        const left = yield* suspendOn(first);
        events.push(ObjectOps.fiber());
        const right = yield* suspendOn(second);
        events.push(ObjectOps.fiber());
        return left - right;
    }
    try {
        let finishA!: (value: number) => void;
        const gate = new Promise<number>(resolve => { finishA = resolve; });
        ObjectOps.setFiber(a);
        const resultA = runWithSuspension(frame(gate, Promise.resolve(3)));
        ObjectOps.setFiber(b);
        const resultB = runWithSuspension(frame(Promise.resolve(2), Promise.resolve(1)));
        expect(resultA).toBeInstanceOf(Promise);
        expect(events).toEqual([a, b]);
        expect(await resultB).toBe(1);
        finishA(10);
        expect(await resultA).toBe(7);
        expect(events).toEqual([a, b, b, b, a, a]);
    } finally {
        ObjectOps.setFiber(originalFiber);
    }
});

test('failed JVM calls reach the enclosing catch and finally, including before the first wait', async () => {
    const failure = new Error('opcode failed');
    const events: string[] = [];
    function* failImmediately(): Generator<Promise<unknown>, never, unknown> {
        throw failure;
    }
    function* caller() {
        try {
            const child = runWithSuspension(failImmediately());
            if (child instanceof Promise) yield* suspendOn(child);
        } catch (error) {
            expect(error).toBe(failure);
            events.push('catch');
            yield* suspendOn(Promise.resolve());
            throw error;
        } finally {
            events.push('finally');
        }
    }
    const result = runWithSuspension(caller());
    expect(result).toBeInstanceOf(Promise);
    await expect(result as Promise<void>).rejects.toBe(failure);
    expect(events).toEqual(['catch', 'finally']);
});

test('a caller waits for its child to acquire and release a contended JVM monitor', async () => {
    const original = ObjectOps.fiber();
    const holder = ObjectOps.allocFiber();
    const waiter = ObjectOps.allocFiber();
    const lock = {};
    const events: string[] = [];
    function* child() {
        const wait = ObjectOps.enterMonitor(lock, waiter);
        if (wait) {
            yield* suspendOn(wait);
        }
        try {
            expect(ObjectOps.fiber()).toBe(waiter);
            events.push('acquired');
        } finally {
            ObjectOps.monitorExit(lock, waiter);
        }
    }
    function* parent() {
        yield* suspendOn(runWithSuspension(child()));
        events.push('returned');
    }
    try {
        expect(ObjectOps.enterMonitor(lock, holder)).toBeUndefined();
        expect(ObjectOps.enterMonitor(lock, holder)).toBeUndefined();
        ObjectOps.setFiber(waiter);
        const result = runWithSuspension(parent());
        expect(result).toBeInstanceOf(Promise);
        expect(events).toEqual([]);
        ObjectOps.setFiber(holder);
        ObjectOps.monitorExit(lock, holder);
        await Promise.resolve();
        expect(events).toEqual([]);
        ObjectOps.monitorExit(lock, holder);
        await result;
        expect(events).toEqual(['acquired', 'returned']);
    } finally {
        ObjectOps.setFiber(original);
    }
});

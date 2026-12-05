import { expect, test } from 'bun:test';
import { deferClassInitialization, initializeClass } from '../src/jvm';
import { AssertionError } from '../src/java/lang/AssertionError';
import { ExceptionInInitializerError } from '../src/java/lang/ExceptionInInitializerError';
import { NoClassDefFoundError } from '../src/java/lang/NoClassDefFoundError';
import { RuntimeException } from '../src/java/lang/RuntimeException';

test('field access initializes after the value is evaluated and restores ordinary properties', () => {
    const events: number[] = [];
    class Table {
        static count = 0;
        static data = () => 2;
    }
    deferClassInitialization(Table, () => {
        events.push(Table.count);
        Table.count = 9;
    });
    const rhs = () => {
        events.push(1);
        return 3;
    };
    Table.count = rhs();
    expect(events).toEqual([1, 0]);
    expect(Table.count).toBe(3);
    expect(Table.data()).toBe(2);
    expect(Object.getOwnPropertyDescriptor(Table, 'count')).toEqual({
        value: 3,
        writable: true,
        enumerable: true,
        configurable: true,
    });
    expect(initializeClass(Table)).toBe(Table);
    expect(events).toEqual([1, 0]);
});

test('a static method initializes on invocation after evaluating its arguments', () => {
    const events: string[] = [];
    class Base {
        static echo<T>(this: T, n: number): T {
            events.push('method ' + n);
            return this;
        }
    }
    class Child extends Base {}
    const unwrapped = Base.echo;
    const descriptor = Object.getOwnPropertyDescriptor(Base, 'echo');
    deferClassInitialization(Base, () => {
        events.push('initialize');
    });
    const captured = Child.echo;
    expect(events).toEqual([]);
    const rhs = () => {
        events.push('argument');
        return 7;
    };
    expect(Child.echo(rhs())).toBe(Child);
    expect(captured.call(Base, 9)).toBe(Base);
    expect(events).toEqual(['argument', 'initialize', 'method 7', 'method 9']);
    expect(Base.echo).toBe(unwrapped);
    expect(Object.getOwnPropertyDescriptor(Base, 'echo')).toEqual(descriptor);
});

test('reading a callable static field initializes immediately, including when it shadows a Function property', () => {
    const value = () => 7;
    let calls = 0;
    class Factory {
        static readonly make = value;

        static length(index: number): number {
            return index;
        }
    }
    Object.defineProperty(Factory, 'name', {
        value: 'javaName',
        configurable: true,
        enumerable: true,
        writable: true,
    });
    deferClassInitialization(Factory, () => {
        calls++;
    });
    expect(Object.getOwnPropertyDescriptor(Factory, 'name')?.get).toBeFunction();
    expect(calls).toBe(0);
    expect(Factory.make).toBe(value);
    expect(calls).toBe(1);
    expect(Factory.name).toBe('javaName');
    expect(initializeClass(Factory).length(3)).toBe(3);
});

test('recursive superclass initialization sees Java defaults in the active subclass', () => {
    const events: number[] = [];
    class Base {
        static number = 0;
    }
    class Middle extends Base {}
    class Child extends Middle {
        static child = 0;
    }
    deferClassInitialization(Base, () => {
        events.push(Child.child);
        Child.child = 1;
        Base.number = 2;
    });
    deferClassInitialization(Child, () => {
        events.push(Child.child, Base.number);
        Child.child = 3;
    });
    expect(events).toEqual([]);
    expect(Child.child).toBe(3);
    expect(Child.number).toBe(2);
    expect(events).toEqual([0, 1, 2]);
});

test('inherited members initialize their declaring class and interface metadata stays passive', () => {
    const order: string[] = [];
    class Base {
        static inherited = 0;
    }
    class Child extends Base {
        static own = 0;
    }
    deferClassInitialization(Base, () => {
        order.push('base');
    });
    deferClassInitialization(Child);
    expect(Child.inherited).toBe(0);
    expect(order).toEqual(['base']);
    class Token {
        static readonly interfaceName = 'pkg/Token';
        static readonly [Symbol.hasInstance] = () => true;
        static readonly mask = 9;
    }
    deferClassInitialization(Token, () => {
        order.push('token');
    });
    expect(Token.interfaceName).toBe('pkg/Token');
    expect({} instanceof Token).toBe(true);
    expect(order).toEqual(['base']);
    expect(Token.mask).toBe(9);
    expect(Child.own).toBe(0);
    expect(order).toEqual(['base', 'token']);
});

test('initialization errors poison subsequent reads, writes, calls, and subclass initialization', () => {
    const cause = new RuntimeException('initializer');
    let attempts = 0;
    class Base {
        static field = 0;

        static run(): number {
            return 4;
        }
    }
    class Child extends Base {
        static own = 0;
    }
    deferClassInitialization(Base, () => {
        attempts++;
        Base.field = 3;
        throw cause;
    });
    deferClassInitialization(Child, () => {
        attempts++;
    });
    const captured = Base.run;
    let first: unknown;
    try {
        initializeClass(Child);
    } catch (error) {
        first = error;
    }
    expect(first).toBeInstanceOf(ExceptionInInitializerError);
    expect((first as ExceptionInInitializerError).getException()).toBe(cause);
    expect((first as ExceptionInInitializerError).getCause()).toBe(cause);
    expect(() => Base.field).toThrow(NoClassDefFoundError);
    expect(() => {
        Base.field = 8;
    }).toThrow(NoClassDefFoundError);
    expect(captured).toThrow(NoClassDefFoundError);
    expect(() => Child.own).toThrow(NoClassDefFoundError);
    expect(attempts).toBe(1);
    const original = new AssertionError('assertion');
    class Fails {}
    deferClassInitialization(Fails, () => {
        throw original;
    });
    expect(() => initializeClass(Fails)).toThrow(original);
    expect(() => initializeClass(Fails)).toThrow(NoClassDefFoundError);
});

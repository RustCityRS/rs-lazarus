// Copied by rs-lazarus from its std/src/jvm/interfaces.ts into the Old School RuneScape (rev 193)
// client (built 2020-11-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Runtime checks for decompiled Java interfaces.
//
// A TypeScript interface does not exist at runtime, so an interface that the bytecode `checkcast`s
// or tests with `instanceof` is emitted together with a token value of the same name, and every
// class that implements it marks its prototype with `markInterfaces`. Subclasses inherit the mark
// through the prototype chain, which matches Java's rule that implementing is inherited.

import { ClassCastException } from '../java/lang/ClassCastException';

const KEY_PREFIX = 'lazarus.iface:';

function interfaceKey(name: string): symbol {
    return Symbol.for(KEY_PREFIX + name);
}

export interface InterfaceToken<T> {
    readonly interfaceName: string;
    [Symbol.hasInstance](value: unknown): value is T;
}

// `name` is the interface's JVM internal name, which is unique within a client.
export function interfaceToken<T>(name: string): InterfaceToken<T> {
    const key = interfaceKey(name);
    return {
        interfaceName: name,
        [Symbol.hasInstance](value: unknown): value is T {
            return typeof value === 'object' && value !== null && (value as Record<symbol, unknown>)[key] === true;
        },
    };
}

/** Whether objects with prototype `proto` implement the interface with JVM name `name` (markInterfaces). */
export function prototypeImplements(proto: object, name: string): boolean {
    return (proto as Record<symbol, unknown>)[interfaceKey(name)] === true;
}

export function markInterfaces(ctor: { readonly prototype: object }, ...names: string[]): void {
    for (const name of names) {
        Object.defineProperty(ctor.prototype, interfaceKey(name), { value: true });
    }
}

// `checkcast` to an interface: null passes, anything not implementing it throws.
export function checkCastInterface<T>(value: unknown, token: InterfaceToken<T>): T | null {
    if (value === null || value === undefined) return null;
    if (!token[Symbol.hasInstance](value)) {
        throw new ClassCastException(`cannot cast to ${token.interfaceName}`);
    }
    return value;
}

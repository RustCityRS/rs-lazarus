// Copied by rs-lazarus from its std/src/jvm/class-initialization.ts into the Old School RuneScape
// (rev 110) client (built 2016-03-24), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { ExceptionInInitializerError } from '../java/lang/ExceptionInInitializerError';
import { NoClassDefFoundError } from '../java/lang/NoClassDefFoundError';
import { JavaError, type Throwable } from './exceptions';

// A Java class can declare its own static name or length, shadowing the Function properties.
type ClassConstructor = { readonly prototype: object };

const pending = new WeakMap<ClassConstructor, () => void>();

/** JVMS §5.5. An active use initializes the declaring class once. */
export function initializeClass<T extends ClassConstructor>(type: T): T {
    pending.get(type)?.();
    return type;
}

/** Installs first-use triggers on the static members of a generated class. */
export function deferClassInitialization(type: ClassConstructor, body?: () => void): void {
    const original: PropertyDescriptorMap = Object.create(null);
    const guarded: PropertyDescriptorMap = Object.create(null);
    const hasInterfaceToken = Object.hasOwn(type, Symbol.hasInstance);
    const className = Object.getOwnPropertyDescriptor(type, 'name')?.value;
    for (const [key, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(type))) {
        if (!descriptor.configurable || (key === 'interfaceName' && hasInterfaceToken)) {
            continue;
        }
        // Function.name and Function.length are JS metadata unless a Java member replaces them.
        if ((key === 'name' || key === 'length') && descriptor.writable === false && !descriptor.enumerable) {
            continue;
        }
        original[key] = descriptor;
        if (!descriptor.enumerable && typeof descriptor.value === 'function') {
            // invokestatic evaluates arguments before initialization. Looking up the method is passive.
            const method = descriptor.value;
            guarded[key] = {
                ...descriptor,
                value(this: unknown, ...args: unknown[]) {
                    initializeClass(type);
                    return Reflect.apply(method, this, args);
                },
            };
        } else {
            guarded[key] = {
                configurable: true,
                enumerable: descriptor.enumerable,
                get: 'value' in descriptor || descriptor.get ? function () {
                    initializeClass(type);
                    return Reflect.get(type, key);
                } : undefined,
                set: descriptor.writable || descriptor.set ? function (value: unknown) {
                    initializeClass(type);
                    Reflect.set(type, key, value);
                } : undefined,
            };
        }
    }
    pending.set(type, () => {
        // A recursive use, including one by the superclass, sees the fields written so far.
        pending.delete(type);
        Object.defineProperties(type, original);
        try {
            for (let parent = Object.getPrototypeOf(type); typeof parent === 'function'; parent = Object.getPrototypeOf(parent)) {
                const initializeParent = pending.get(parent);
                if (initializeParent) {
                    initializeParent();
                    break;
                }
            }
            body?.();
        } catch (cause) {
            const failure = cause instanceof JavaError ? cause : new ExceptionInInitializerError(cause as Throwable);
            pending.set(type, () => {
                throw new NoClassDefFoundError(`Could not initialize class ${typeof className === 'string' ? className : ''}`, failure);
            });
            Object.defineProperties(type, guarded);
            throw failure;
        }
    });
    Object.defineProperties(type, guarded);
}

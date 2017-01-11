// Copied by rs-lazarus from its std/src/java/lang/reflect/Method.ts into the Old School RuneScape
// (rev 130) client (built 2017-01-11), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { AccessibleObject } from './AccessibleObject';
import { Class } from '../Class';
import { unboxReflectArg } from './unbox';

export type MethodHook = (target: unknown, args: Array<unknown> | null) => unknown;

// java.lang.reflect.Method
export class Method extends AccessibleObject {
    // java.lang.reflect.Method.clazz:Ljava/lang/Class;
    public readonly declaringClass: string;
    // java.lang.reflect.Method.name:Ljava/lang/String;
    public readonly name: string;
    private readonly impl?: MethodHook;

    // Builds the browser reflection handle for a method supplied by java.lang.Class.
    constructor(declaringClass: string, name: string, impl?: MethodHook, private readonly descriptor = '()V', private readonly modifiers = 0) {
        super();
        this.declaringClass = declaringClass;
        this.name = name;
        this.impl = impl;
    }

    // java.lang.reflect.Method.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }

    // Resolves a JVM descriptor from this reflected method to its java.lang.Class.
    private type(descriptor: string): Class {
        const primitives: Record<string, string> = { V: 'void', Z: 'boolean', B: 'byte', C: 'char', S: 'short', I: 'int', J: 'long', F: 'float', D: 'double' };
        const name = descriptor.startsWith('L') ? descriptor.slice(1, -1) : descriptor;
        return Class.literal(primitives[name] ?? name.replaceAll('/', '.'));
    }

    // java.lang.reflect.Method.getParameterTypes()[Ljava/lang/Class;
    getParameterTypes(): Class[] {
        const params = this.descriptor.slice(1, this.descriptor.indexOf(')'));
        return (params.match(/\[*(?:L[^;]+;|[ZBCSIJFD])/g) ?? []).map(type => this.type(type));
    }

    // java.lang.reflect.Method.getReturnType()Ljava/lang/Class;
    getReturnType(): Class {
        return this.type(this.descriptor.split(')')[1]);
    }

    // java.lang.reflect.Method.invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;
    invoke(target: unknown, args: Array<unknown> | null): unknown {
        if (this.impl) {
            return this.impl(target, args);
        }
        // No hook: a method of the client's own classes, which keeps its JVM name when it is
        // called reflectively (e.g. the signlink's `listmodes`, `enter`, `movemouse`).
        if (target !== null && typeof target === 'object') {
            const fn = (target as Record<string, unknown>)[this.name];
            if (typeof fn === 'function') {
                return (fn as (...a: unknown[]) => unknown).apply(target, (args ?? []).map(unboxReflectArg));
            }
        }
        return null;
    }

    // java.lang.reflect.Method.getModifiers()I
    getModifiers(): number {
        return this.modifiers;
    }
}

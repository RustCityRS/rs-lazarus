import { AccessibleObject } from './AccessibleObject';
import { unboxReflectArg } from './unbox';

export type MethodHook = (target: unknown, args: Array<unknown> | null) => unknown;

// java.lang.reflect.Method
export class Method extends AccessibleObject {
    // java.lang.reflect.Method.clazz:Ljava/lang/Class;
    public readonly declaringClass: string;
    // java.lang.reflect.Method.name:Ljava/lang/String;
    public readonly name: string;
    private readonly impl?: MethodHook;

    constructor(declaringClass: string, name: string, impl?: MethodHook) {
        super();
        this.declaringClass = declaringClass;
        this.name = name;
        this.impl = impl;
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
        return 0;
    }
}

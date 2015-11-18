// Copied by rs-lazarus from its std/src/jvm/exceptions.ts into the Old School RuneScape (rev 100)
// client (built 2015-11-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Java exception runtime helpers & cast checks.
import { ClassCastException } from '../java/lang/ClassCastException';
import { Error as JavaError } from '../java/lang/Error';
import { Exception } from '../java/lang/Exception';
import { NullPointerException } from '../java/lang/NullPointerException';
import { RuntimeException } from '../java/lang/RuntimeException';
import { Throwable } from '../java/lang/Throwable';

export { JavaError, Exception, RuntimeException, Throwable };

export function isStackOverflow(error: unknown): boolean {
    return (
        error instanceof Error &&
        ((error instanceof RangeError && /maximum call stack size exceeded/i.test(error.message)) ||
            (error.name === 'InternalError' && /too much recursion/i.test(error.message)))
    );
}

export function isJavaRuntimeException(error: unknown): error is RuntimeException {
    return (
        error instanceof Error &&
        !(error instanceof JavaError) &&
        (error instanceof RuntimeException || !(error instanceof Exception)) &&
        !isStackOverflow(error)
    );
}

// JVM checkcast tests the class prototype, including classes with a protected constructor.
export function checkCast<T>(value: unknown, ctor: {
    readonly prototype: T;
    readonly name: unknown;
    [Symbol.hasInstance](value: unknown): boolean;
}): T | null {
    if (value === null || value === undefined) return null;
    if (!(value instanceof ctor)) {
        throw new ClassCastException(`cannot cast to ${ctor.name}`);
    }
    return value as T;
}

export function checkCastString(value: unknown): string | null {
    if (value === null || value === undefined) return null;
    if (typeof value !== 'string') {
        throw new ClassCastException('expected java.lang.String');
    }
    return value;
}

// java.lang.Throwable
export const ThrowableOps = {
    // java.lang.Throwable.printStackTrace()V
    // java.lang.Throwable.printStackTrace(Ljava/io/PrintStream;)V
    // java.lang.Throwable.printStackTrace(Ljava/io/PrintWriter;)V
    printStackTrace(ex: unknown, out?: unknown): void {
        if (ex instanceof Throwable) {
            ex.printStackTrace(out);
            return;
        }
        if (ex == null) {
            throw new NullPointerException();
        }
        const text =
            ex instanceof Error
                ? ex.stack || (ex.message ? `${ex.name}: ${ex.message}` : ex.name)
                : String(ex);
        if (
            out !== undefined &&
            out !== null &&
            typeof out === 'object' &&
            'println' in out &&
            typeof (out as { println?: unknown }).println === 'function'
        ) {
            (out as { println(s: string): void }).println(text);
            return;
        }
        console.error(ex);
    },
    // java.lang.Throwable.getMessage()Ljava/lang/String;
    getMessage(ex: unknown): string | null {
        if (ex instanceof Error) {
            return ex.message || null;
        }
        return ex === null || ex === undefined ? null : String(ex);
    },
    // java.lang.Throwable.toString()Ljava/lang/String;
    toString(ex: unknown): string {
        if (ex instanceof Error) {
            return ex.message ? `${ex.name}: ${ex.message}` : ex.name;
        }
        return String(ex);
    },
};

// Copied by rs-lazarus from its std/src/java/lang/Comparable.ts into the Old School RuneScape (rev
// 171) client (built 2018-05-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCastInterface, checkCastString, interfaceToken, requireNonNull, StringOps } from '../../jvm';

// java.lang.Comparable
export interface Comparable<T = unknown> {
    // java.lang.Comparable.compareTo(Ljava/lang/Object;)I
    compareTo(other: T | null): number;
}

// Java strings use the native TypeScript string representation in value positions.
export namespace Comparable {
    export type Value<T = unknown> = Comparable<T> | (string extends T ? string : never);
}

const objectToken = interfaceToken<Comparable>('java/lang/Comparable');

// java.lang.Comparable.compareTo(Ljava/lang/Object;)I after a successful receiver checkcast.
function compareToChecked(receiver: Comparable.Value | null, other: unknown): number {
    if (typeof receiver === 'string') {
        return StringOps.compareTo(receiver, checkCastString(other));
    }
    return requireNonNull(receiver).compareTo(other);
}

// java.lang.Comparable
export const Comparable = {
    interfaceName: objectToken.interfaceName,

    [Symbol.hasInstance](value: unknown): value is Comparable.Value {
        return typeof value === 'string' || objectToken[Symbol.hasInstance](value);
    },

    // java.lang.Comparable.compareTo(Ljava/lang/Object;)I
    compareTo(receiver: unknown, other: unknown): number {
        return compareToChecked(checkCastInterface(receiver, Comparable), other);
    },

    compareToChecked,
};

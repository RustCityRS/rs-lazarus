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

// java.lang.Comparable
export const Comparable = {
    interfaceName: objectToken.interfaceName,

    [Symbol.hasInstance](value: unknown): value is Comparable.Value {
        return typeof value === 'string' || objectToken[Symbol.hasInstance](value);
    },

    // java.lang.Comparable.compareTo(Ljava/lang/Object;)I
    compareTo(receiver: unknown, other: unknown): number {
        if (typeof receiver === 'string') {
            return StringOps.compareTo(receiver, checkCastString(other));
        }
        const comparable = requireNonNull(checkCastInterface(receiver, objectToken));
        return comparable.compareTo(other);
    },
};

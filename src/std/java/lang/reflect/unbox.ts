// Copied by rs-lazarus from its std/src/java/lang/reflect/unbox.ts into the Old School RuneScape
// (rev 207) client (built 2022-08-12), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// Only Number is imported: Boolean, Character and the numbers obtain class mirrors in their static
// initialisers, and Class imports the reflection classes, so importing them here would be a
// load-order cycle.
import { Number as LangNumber } from '../Number';

/** Reflection passes primitives boxed; the decompiled methods and constructors take them plain. */
export function unboxReflectArg(value: unknown): unknown {
    if (value instanceof LangNumber) return (value as unknown as { value: number | bigint }).value;
    if (value !== null && typeof value === 'object') {
        const boxed = value as { booleanValue?: () => boolean; charValue?: () => number };
        if (typeof boxed.booleanValue === 'function') return boxed.booleanValue();
        if (typeof boxed.charValue === 'function') return boxed.charValue();
    }
    return value;
}

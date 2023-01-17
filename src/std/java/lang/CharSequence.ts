// Copied by rs-lazarus from its std/src/java/lang/CharSequence.ts into the Old School RuneScape
// (rev 211) client (built 2023-01-17), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { StringOps, requireNonNull } from '../../jvm';

// java.lang.CharSequence
export type CharSequence = string | {
    // java.lang.CharSequence.length()I
    length(): number;
    // java.lang.CharSequence.charAt(I)C
    charAt(index: number): number;
};

// java.lang.CharSequence methods for Java strings and other implementations.
export const CharSequence = {
    // java.lang.CharSequence.toString()Ljava/lang/String;
    toString(value: CharSequence | null): string {
        return requireNonNull(value).toString();
},
    // java.lang.CharSequence.length()I
    length(value: CharSequence | null): number {
        return typeof value === 'string' ? value.length : requireNonNull(value).length();
    },
    // java.lang.CharSequence.charAt(I)C
    charAt(value: CharSequence | null, index: number): number {
        return typeof value === 'string' ? StringOps.charAt(value, index) : requireNonNull(value).charAt(index);
    },
};

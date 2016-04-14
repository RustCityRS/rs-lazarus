// Copied by rs-lazarus from its std/src/jvm/character.ts into the Old School RuneScape (rev 112)
// client (built 2016-04-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { blockIndex, recordIndex, flags, upperDelta, lowerDelta, titleDelta, foldDelta } from './character-data';

/** java.lang.Character properties encoded by GenerateCharacterData. */
export const enum CharFlag {
    Upper = 1,
    Title = 2,
    Letter = 4,
    Digit = 8,
    Space = 16,
}

/** Index of the Java 8 java.lang.Character record for an unsigned UTF-16 code unit. */
function record(c: number): number {
    return recordIndex[(blockIndex[c >>> 4] << 4) | (c & 15)];
}

/** java.lang.Character case, letter, digit and separator predicates for a char. */
export function charFlags(ch: number): number {
    return flags[record(ch & 0xffff)];
}

/** java.lang.Character.toUpperCase(C)C */
export function upperChar(ch: number): number {
    const c = ch & 0xffff;
    return c + upperDelta[record(c)];
}

/** java.lang.Character.toLowerCase(C)C */
export function lowerChar(ch: number): number {
    const c = ch & 0xffff;
    return c + lowerDelta[record(c)];
}

/** java.lang.Character.toTitleCase(C)C */
export function titleChar(ch: number): number {
    const c = ch & 0xffff;
    return c + titleDelta[record(c)];
}

/** java.lang.String.equalsIgnoreCase compares Character.toLowerCase(Character.toUpperCase(c)). */
export function foldChar(ch: number): number {
    const c = ch & 0xffff;
    return c + foldDelta[record(c)];
}

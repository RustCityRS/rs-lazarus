// Copied by rs-lazarus from its std/src/jvm/arrays.ts into the Old School RuneScape (rev 129)
// client (built 2016-12-08), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Monomorphic array helpers with the JVM's null and bounds checks.
//
// A typed array never holds `undefined`, so an int index is in bounds exactly when the element it
// reads is not `undefined` (negative and too-large indices both read `undefined`). JITs type an
// in-bounds typed-array load as a number and drop that test, where a separate `index < length`
// comparison stays in the loop; each helper is also small enough for V8 to always inline (at most
// 27 bytes of bytecode). Reading or writing through a null array throws a TypeError, which callers
// already treat as a NullPointerException. Indices are Java ints.

import { NullPointerException } from '../java/lang/NullPointerException';

// java.util.Objects.requireNonNull(Ljava/lang/Object;)Ljava/lang/Object;
export function requireNonNull<T>(value: T | null | undefined): T {
    if (value === null || value === undefined) {
        throw new NullPointerException();
    }
    return value;
}

function outOfBounds(index: number): never {
    throw new RangeError('ArrayIndexOutOfBoundsException: ' + index);
}

export function arrayAtBool(array: Uint8Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value !== 0 ? 1 : 0;
}

export function arrayPutBool(array: Uint8Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value & 1;
}

export function arrayAtI8(array: Int8Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutI8(array: Int8Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtI16(array: Int16Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutI16(array: Int16Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtU16(array: Uint16Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutU16(array: Uint16Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtI32(array: Int32Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutI32(array: Int32Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtB64(array: BigInt64Array | null, index: number): bigint {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutB64(array: BigInt64Array | null, index: number, value: bigint): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtF32(array: Float32Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutF32(array: Float32Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

export function arrayAtF64(array: Float64Array | null, index: number): number {
    const value = array![index];
    if (value === undefined) outOfBounds(index);
    return value;
}

export function arrayPutF64(array: Float64Array | null, index: number, value: number): void {
    if (array![index] === undefined) outOfBounds(index);
    array![index] = value;
}

// An object array can have holes (`new Array<T>(n)` filled in a loop right after), and a hole
// reads `undefined` like an index out of range does; the rare `undefined` read sorts them out.

/** an `undefined` element: a hole (Java's null) or an index out of range */
function objectMiss(array: ArrayLike<unknown>, index: number): null {
    if (index >>> 0 >= array.length) outOfBounds(index);
    return null;
}

export function arrayAtObj<T>(array: ArrayLike<T> | null, index: number): T {
    const value = array![index];
    if (value === undefined) return objectMiss(array!, index) as T;
    return value;
}

export function arrayPutObj<T>(array: { readonly length: number; [index: number]: T } | null, index: number, value: T): void {
    if (array![index] === undefined) objectMiss(array!, index);
    array![index] = value;
}

export const enum MultiArrayLeafKind {
    Bool = 0,
    I8 = 1,
    I16 = 2,
    U16 = 3,
    I32 = 4,
    I64 = 5,
    F32 = 6,
    F64 = 7,
    Obj = 8,
}

export function newMultiArray<T>(dims: readonly number[], leafKind: MultiArrayLeafKind, depth = 0): T {
    const len = dims[depth] | 0;
    if (len < 0) throw new RangeError('NegativeArraySizeException: ' + len);
    if (depth === dims.length - 1) {
        switch (leafKind) {
            case MultiArrayLeafKind.Bool:
                return new Uint8Array(len) as T;
            case MultiArrayLeafKind.I8:
                return new Int8Array(len) as T;
            case MultiArrayLeafKind.I16:
                return new Int16Array(len) as T;
            case MultiArrayLeafKind.U16:
                return new Uint16Array(len) as T;
            case MultiArrayLeafKind.I32:
                return new Int32Array(len) as T;
            case MultiArrayLeafKind.I64:
                return new BigInt64Array(len) as T;
            case MultiArrayLeafKind.F32:
                return new Float32Array(len) as T;
            case MultiArrayLeafKind.F64:
                return new Float64Array(len) as T;
            case MultiArrayLeafKind.Obj:
                return new Array<unknown>(len).fill(null) as T;
        }
    }
    const arr = new Array<unknown>(len);
    for (let i = 0; i < len; i++) {
        arr[i] = newMultiArray<unknown>(dims, leafKind, depth + 1);
    }
    return arr as T;
}

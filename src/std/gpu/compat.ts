// Copied by rs-lazarus from its std/src/gpu/compat.ts into the Old School RuneScape (rev 142)
// client (built 2017-05-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

export interface GlCanvas {
    isDisplayable(): boolean;
    getSize(): { readonly width: number; readonly height: number };
}

export function arrayAt<T>(array: ArrayLike<T> | null, index: number): T {
    index |= 0;
    if (array === null) throw new TypeError('Null array');
    if (index < 0 || index >= array.length) throw new RangeError('array index ' + index);
    return array[index];
}

export function arrayPut<T>(
    array: { readonly length: number; [index: number]: T } | null,
    index: number,
    value: T,
): void {
    index |= 0;
    if (array === null) throw new TypeError('Null array');
    if (index < 0 || index >= array.length) throw new RangeError('array index ' + index);
    array[index] = value;
}

export function arrayAtU8(array: Uint8Array | null, index: number): number {
    index |= 0;
    if (array === null) throw new TypeError('Null array');
    if (index < 0 || index >= array.length) throw new RangeError('array index ' + index);
    return array[index];
}

export function arrayPutU8(array: Uint8Array | null, index: number, value: number): void {
    index |= 0;
    if (array === null) throw new TypeError('Null array');
    if (index < 0 || index >= array.length) throw new RangeError('array index ' + index);
    array[index] = value;
}

export function floatWords(array: Float32Array | null): Int32Array | null {
    return array === null ? null : new Int32Array(array.buffer, array.byteOffset, array.length);
}

export function bitCeil(value: number): number {
    value = (value - 1) | 0;
    value |= value >>> 1;
    value |= value >>> 2;
    value |= value >>> 4;
    value |= value >>> 8;
    value |= value >>> 16;
    return (value + 1) | 0;
}

export function bitLength(value: number): number {
    let count = 0;
    if (value < 0 || value >= 65536) {
        count += 16;
        value >>>= 16;
    }
    if (value >= 256) {
        count += 8;
        value >>>= 8;
    }
    if (value >= 16) {
        count += 4;
        value >>>= 4;
    }
    if (value >= 4) {
        count += 2;
        value >>>= 2;
    }
    if (value >= 2) {
        count++;
        value >>>= 1;
    }
    return value + count;
}

export function isPowerOfTwo(value: number): boolean {
    return (value & -value) === value;
}

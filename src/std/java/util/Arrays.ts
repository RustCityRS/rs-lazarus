// Copied by rs-lazarus from its std/src/java/util/Arrays.ts into the Old School RuneScape (rev 213)
// client (built 2023-04-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../jvm';
import { compare } from './ordering';
import { Float } from '../lang/Float';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import type { Comparator } from './Comparator';

// java.util.Arrays
export class Arrays {
    // java.util.Arrays.copyOf([Ljava/lang/Object;I)[Ljava/lang/Object;
    static copyOf<T>(source: T[] | null, length: number): (T | null)[];

    // java.util.Arrays.copyOf([BI)[B
    static copyOf(source: Int8Array | null, length: number): Int8Array;

    // java.util.Arrays.copyOf([II)[I
    static copyOf(source: Int32Array | null, length: number): Int32Array;

    // java.util.Arrays.copyOf([JI)[J
    static copyOf(source: BigInt64Array | null, length: number): BigInt64Array;

    // Implements the java.util.Arrays.copyOf overloads above.
    static copyOf(source: unknown[] | Int8Array | Int32Array | BigInt64Array | null, length: number): unknown[] | Int8Array | Int32Array | BigInt64Array {
        const src = requireNonNull(source);
        if (length < 0) {
            throw new RangeError('NegativeArraySizeException');
        }
        if (src instanceof BigInt64Array) {
            const out = new BigInt64Array(length);
            out.set(src.subarray(0, length));
            return out;
        }
        if (src instanceof Int8Array || src instanceof Int32Array) {
            const out = src instanceof Int8Array ? new Int8Array(length) : new Int32Array(length);
            out.set(src.subarray(0, length));
            return out;
        }
        const result = src.slice(0, length);
        if (length > src.length) {
            result.length = length;
            result.fill(null, src.length);
        }
        return result;
    }

    // java.util.Arrays.copyOfRange([BII)[B
    static copyOfRange(source: Int8Array | null, from: number, to: number): Int8Array {
        const src = requireNonNull(source);
        if (from > to) {
            throw new IllegalArgumentException();
        }
        if (from < 0 || from > src.length) {
            throw new RangeError('ArrayIndexOutOfBoundsException');
        }
        const result = new Int8Array(to - from);
        result.set(src.subarray(from, to));
        return result;
    }

    // java.util.Arrays.fill([II)V
    // java.util.Arrays.fill([BB)V
    // java.util.Arrays.fill([SS)V
    // java.util.Arrays.fill([ZZ)V
    // java.util.Arrays.fill([Ljava/lang/Object;Ljava/lang/Object;)V
    // java.util.Arrays.fill([IIII)V
    // java.util.Arrays.fill([JIIJ)V
    // java.util.Arrays.fill([Ljava/lang/Object;IILjava/lang/Object;)V
    static fill<T>(array: { length: number; fill(value: T, from?: number, to?: number): unknown } | null,
        first: T | number | boolean, to?: number, value?: T | boolean): void {
        const dest = requireNonNull(array);
        if (to === undefined) {
            dest.fill(first as T);
            return;
        }
        const from = first as number;
        checkRange(dest.length, from, to);
        dest.fill(value as T, from, to);
    }

    // java.util.Arrays.hashCode([F)I
    static hashCode(values: Float32Array | null): number {
        if (!values) {
            return 0;
        }
        let hash = 1;
        for (let i = 0; i < values.length; i++) {
            hash = (Math.imul(31, hash) + Float.floatToIntBits(values[i])) | 0;
        }
        return hash;
    }

    // java.util.Arrays.sort([I)V
    // java.util.Arrays.sort([JII)V
    // java.util.Arrays.sort([Ljava/lang/Object;)V
    // java.util.Arrays.sort([Ljava/lang/Object;Ljava/util/Comparator;)V
    // java.util.Arrays.sort([Ljava/lang/Object;II)V
    // java.util.Arrays.sort([Ljava/lang/Object;IILjava/util/Comparator;)V
    static sort<T>(values: Int32Array | BigInt64Array | Array<T | null> | null,
        first?: number | Comparator<T> | null, to?: number, comparator?: Comparator<T> | null): void {
        const a = requireNonNull(values);
        const from = typeof first === 'number' ? first : 0;
        const end = to ?? a.length;
        checkRange(a.length, from, end);
        if (a instanceof Int32Array || a instanceof BigInt64Array) {
            a.subarray(from, end).sort();
            return;
        }
        const cmp = typeof first === 'object' ? first : comparator;
        const order = (x: T | null, y: T | null) => compare(x, y, cmp);
        if (from === 0 && end === a.length) {
            a.sort(order);
        } else {
            const sorted = a.slice(from, end).sort(order);
            for (let i = 0; i < sorted.length; i++) {
                a[from + i] = sorted[i];
            }
        }
    }

    // java.util.Arrays.sort([Ljava/lang/Object;Ljava/util/Comparator;)V with a typed bridge target.
    static sortBy<T, C extends Comparator<T>>(
        values: Array<T | null> | null, comparator: C,
        method: (this: C, left: T | null, right: T | null) => number,
        accepts: (value: T) => boolean,
    ): void {
        const array = requireNonNull(values);
        if (array.length < 2) return;
        // Java reference arrays are plain JS arrays. Validate each element once. On a
        // mismatch, run the erased comparator so it throws at the original comparison.
        for (let i = 0; i < array.length; i++) {
            const value = array[i];
            if (value !== null && !accepts(value)) {
                Arrays.sort(array, comparator);
                return;
            }
        }
        array.sort(method.bind(comparator));
    }
}

function checkRange(length: number, from: number, to: number): void {
    if (from > to) throw new IllegalArgumentException();
    if (from < 0 || to > length) {
        throw new RangeError('ArrayIndexOutOfBoundsException');
}
}

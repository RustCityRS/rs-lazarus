import { StringOps, requireNonNull } from '../../jvm';
import type { Comparable } from '../lang/Comparable';
import { Float } from '../lang/Float';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import type { Comparator } from './Comparator';

// java.util.Arrays
export class Arrays {
    // java.util.Arrays.copyOf([Ljava/lang/Object;I)[Ljava/lang/Object;
    static copyOf<T>(source: T[] | null, length: number): (T | null)[];
    // java.util.Arrays.copyOf([BI)[B
    static copyOf(source: Int8Array | null, length: number): Int8Array;
    // Implements the java.util.Arrays.copyOf overloads above.
    static copyOf(source: unknown[] | Int8Array | null, length: number): unknown[] | Int8Array {
        const src = requireNonNull(source);
        if (length < 0) throw new RangeError('NegativeArraySizeException');
        if (src instanceof Int8Array) return Arrays.copyOfRange(src, 0, length);
        const result = src.slice(0, length);
        while (result.length < length) result.push(null);
        return result;
    }

    // java.util.Arrays.copyOfRange([BII)[B
    static copyOfRange(source: Int8Array | null, from: number, to: number): Int8Array {
        const src = requireNonNull(source);
        if (from > to) throw new IllegalArgumentException();
        if (from < 0 || from > src.length) throw new RangeError('ArrayIndexOutOfBoundsException');
        const result = new Int8Array(to - from);
        result.set(src.subarray(from, to));
        return result;
    }

    // java.util.Arrays.fill([II)V
    static fill(array: Int32Array | null, value: number): void;
    // java.util.Arrays.fill([IIII)V
    static fill(array: Int32Array | null, from: number, to: number, value: number): void;
    // Implements the java.util.Arrays.fill overloads above.
    static fill(array: Int32Array | null, first: number, to?: number, value?: number): void {
        const dest = requireNonNull(array);
        if (to === undefined) { dest.fill(first); return; }
        if (first > to) throw new IllegalArgumentException();
        if (first < 0 || to > dest.length) throw new RangeError('ArrayIndexOutOfBoundsException');
        dest.fill(value!, first, to);
    }

    // java.util.Arrays.hashCode([F)I
    static hashCode(values: Float32Array | null): number {
        if (!values) return 0;
        let hash = 1;
        for (let i = 0; i < values.length; i++) {
            hash = (Math.imul(31, hash) + Float.floatToIntBits(values[i])) | 0;
        }
        return hash;
    }

    // java.util.Arrays.sort([I)V
    // java.util.Arrays.sort([Ljava/lang/Object;)V
    // java.util.Arrays.sort([Ljava/lang/Object;Ljava/util/Comparator;)V
    static sort(values: Int32Array | unknown[] | null, comparator?: Comparator | null): void {
        const a = requireNonNull(values);
        if (a instanceof Int32Array) { a.sort(); return; }
        a.sort((left, right) => comparator ? comparator.compare(left, right)
            : typeof left === 'string' ? StringOps.compareTo(left, right as string)
            : (requireNonNull(left) as Comparable).compareTo(right));
    }
}

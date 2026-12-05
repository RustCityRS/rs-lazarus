import { Comparable } from '../lang/Comparable';
import type { Comparator } from './Comparator';

// Natural ordering used by java.util.Arrays, Collections, TreeSet and PriorityQueue.
export function compare<T>(left: T | null, right: T | null, comparator?: Comparator<T> | null): number {
    if (comparator) {
        return comparator.compare(left, right);
    }
    return Comparable.compareTo(left, right);
}

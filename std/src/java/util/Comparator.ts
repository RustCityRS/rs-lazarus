import { requireNonNull } from '../../jvm';

// java.util.Comparator
export interface Comparator<T = unknown> {
    // java.util.Comparator.compare(Ljava/lang/Object;Ljava/lang/Object;)I
    compare(left: T | null, right: T | null): number;
}

// java.util.Comparator
export const Comparator = {
    // java.util.Comparator.compare(Ljava/lang/Object;Ljava/lang/Object;)I
    compare(receiver: Comparator | null, left: unknown, right: unknown): number {
        return requireNonNull(receiver).compare(left, right);
    },
};

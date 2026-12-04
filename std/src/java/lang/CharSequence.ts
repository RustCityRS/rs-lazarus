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

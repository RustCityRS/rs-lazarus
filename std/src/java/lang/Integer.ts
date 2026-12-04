import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import { Class } from './Class';
import type { Comparable } from './Comparable';
import { Number as LangNumber } from './Number';
import { NumberFormatException } from './NumberFormatException';

// java.lang.Integer
export class Integer extends LangNumber implements Comparable<Integer> {
    // java.lang.Integer.MIN_VALUE:I
    static readonly MIN_VALUE: number = -2147483648;
    // java.lang.Integer.MAX_VALUE:I
    static readonly MAX_VALUE: number = 2147483647;
    // java.lang.Integer.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('int');
    private static readonly cache = Array.from({ length: 256 }, (_, i) => new Integer(i - 128));
    // java.lang.Integer.value:I
    private readonly value: number;

    // java.lang.Integer.<init>(I)V
    // java.lang.Integer.<init>(Ljava/lang/String;)V
    constructor(value: number | string | null = 0) {
        super();
        this.value = typeof value === 'number' ? value | 0 : Integer.parseInt(value);
    }

    // java.lang.Integer.rotateLeft(II)I
    static rotateLeft(value: number, distance: number): number {
        return (value << distance) | (value >>> -distance);
    }

    // java.lang.Integer.rotateRight(II)I
    static rotateRight(value: number, distance: number): number {
        return (value >>> distance) | (value << -distance);
    }

    // java.lang.Integer.valueOf(I)Ljava/lang/Integer;
    static override valueOf(value: number): Integer {
        return value >= -128 && value <= 127 ? Integer.cache[value + 128] : new Integer(value);
    }

    // java.lang.Integer.toHexString(I)Ljava/lang/String;
    static toHexString(value: number): string {
        return (value >>> 0).toString(16);
    }

    // java.lang.Integer.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return other instanceof Integer && this.value === other.value;
    }

    // java.lang.Integer.compareTo(Ljava/lang/Integer;)I
    // java.lang.Integer.compareTo(Ljava/lang/Object;)I
    compareTo(other: Integer | null): number {
        const value = requireNonNull(checkCast(other, Integer)).value;
        return this.value < value ? -1 : this.value === value ? 0 : 1;
    }

    // java.lang.Integer.hashCode()I
    hashCode(): number {
        return this.value;
    }

    // java.lang.Integer.toString()Ljava/lang/String;
    override toString(): string {
        return String(this.value);
    }

    // java.lang.Integer.intValue()I
    override intValue(): number {
        return this.value;
    }

    // java.lang.Integer.longValue()J
    override longValue(): bigint {
        return BigInt(this.value);
    }

    // java.lang.Integer.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }

    // java.lang.Integer.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }

    // java.lang.Integer.toString(I)Ljava/lang/String;
    // java.lang.Integer.toString(II)Ljava/lang/String;
    static override toString(i: number, radix = 10): string {
        const r = radix < 2 || radix > 36 ? 10 : radix | 0;
        return (i | 0).toString(r);
    }

    // java.lang.Integer.parseInt(Ljava/lang/String;I)I
    static parseInt(s: string | null, radix = 10): number {
        const str = requireNonNull(s).trim();
        const parsed = globalThis.Number.parseInt(str, radix | 0);
        if (globalThis.Number.isNaN(parsed)) {
            throw new NumberFormatException(str);
        }
        return parsed | 0;
    }
}

markInterfaces(Integer, 'java/lang/Comparable');

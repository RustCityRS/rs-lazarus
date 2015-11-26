// Copied by rs-lazarus from its std/src/java/lang/Integer.ts into the Old School RuneScape (rev
// 101) client (built 2015-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import { Class } from './Class';
import { Character } from './Character';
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

    // java.lang.Integer.decode(Ljava/lang/String;)Ljava/lang/Integer;
    static decode(text: string | null): Integer {
        const value = requireNonNull(text);
        const negative = value[0] === '-';
        let index = negative || value[0] === '+' ? 1 : 0;
        let radix = 10;
        if (value.startsWith('0x', index) || value.startsWith('0X', index)) {
            radix = 16;
            index += 2;
        } else if (value[index] === '#') {
            radix = 16;
            index++;
        } else if (value[index] === '0' && value.length > index + 1) {
            radix = 8;
            index++;
        }
        return Integer.valueOf(Integer.parseDigits(value, index, negative, radix));
    }

    // java.lang.Integer.parseInt(Ljava/lang/String;)I
    // java.lang.Integer.parseInt(Ljava/lang/String;I)I
    static parseInt(s: string | null, radix = 10): number {
        if (s === null || radix < 2 || radix > 36) {
            throw new NumberFormatException(s);
        }
        const negative = s[0] === '-';
        return Integer.parseDigits(s, negative || s[0] === '+' ? 1 : 0, negative, radix);
    }

    // Parses the signed magnitude of java.lang.Integer.parseInt and decode.
    private static parseDigits(text: string, start: number, negative: boolean, radix: number): number {
        if (start === text.length) {
            throw new NumberFormatException(text);
        }
        const limit = negative ? 2147483648 : Integer.MAX_VALUE;
        let value = 0;
        for (let i = start; i < text.length; i++) {
            const digit = Character.digit(text.charCodeAt(i), radix);
            value = value * radix + digit;
            if (digit < 0 || value > limit) {
                throw new NumberFormatException(text);
            }
        }
        return (negative ? -value : value) | 0;
    }
}

markInterfaces(Integer, 'java/lang/Comparable');
Class.describe(Integer, 'java.lang.Integer', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});

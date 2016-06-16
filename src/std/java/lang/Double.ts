// Copied by rs-lazarus from its std/src/java/lang/Double.ts into the Old School RuneScape (rev 116)
// client (built 2016-06-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, compareFloatingPoint, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { NumberFormatException } from './NumberFormatException';
import { NullPointerException } from './NullPointerException';
import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Double
export class Double extends LangNumber implements Comparable<Double> {
    // java.lang.Double.POSITIVE_INFINITY:D
    static readonly POSITIVE_INFINITY: number = Infinity;
    // java.lang.Double.NEGATIVE_INFINITY:D
    static readonly NEGATIVE_INFINITY: number = -Infinity;
    // java.lang.Double.NaN:D
    static readonly NaN: number = Number.NaN;
    // java.lang.Double.MAX_VALUE:D
    static readonly MAX_VALUE: number = Number.MAX_VALUE;
    // java.lang.Double.MIN_NORMAL:D
    static readonly MIN_NORMAL: number = 2 ** -1022;
    // java.lang.Double.MIN_VALUE:D
    static readonly MIN_VALUE: number = Number.MIN_VALUE;
    // java.lang.Double.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('double');
    // java.lang.Double.value:D
    private readonly value: number;

    // java.lang.Double.<init>(D)V
    // java.lang.Double.<init>(Ljava/lang/String;)V
    constructor(value: number | string | null = 0) {
        super();
        this.value = typeof value === 'number' ? value : Double.valueOf(value).doubleValue();
    }

    // java.lang.Double.valueOf(Ljava/lang/String;)Ljava/lang/Double;
    static override valueOf(text: string | null): Double {
        if (text === null) {
            throw new NullPointerException();
        }
        const value = text.trim();
        if (!/^[+-]?(?:NaN|Infinity|(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?[fFdD]?)$/.test(value)) {
            throw new NumberFormatException(text);
        }
        return new Double(Number(value.replace(/[fFdD]$/, '')));
    }

    // java.lang.Double.parseDouble(Ljava/lang/String;)D
    static parseDouble(text: string | null): number {
        return Double.valueOf(text).doubleValue();
    }

    // java.lang.Double.toString(D)Ljava/lang/String;
    static override toString(value: number): string {
        if (!Number.isFinite(value)) {
            return String(value);
        }
        if (Object.is(value, -0)) {
            return '-0.0';
        }
        const abs = Math.abs(value);
        if (abs && (abs < 0.001 || abs >= 1e7)) {
            const [digits, exponent] = value.toExponential().split('e');
            return (digits.includes('.') ? digits : digits + '.0') + 'E' + Number(exponent);
        }
        return Number.isInteger(value) ? value + '.0' : String(value);
    }

    // java.lang.Double.compareTo(Ljava/lang/Double;)I
    // java.lang.Double.compareTo(Ljava/lang/Object;)I
    compareTo(other: Double | null): number {
        const value = requireNonNull(checkCast(other, Double)).value;
        return compareFloatingPoint(this.value, value);
    }

    // java.lang.Double.isNaN()Z
    isNaN(): boolean {
        return Number.isNaN(this.value);
    }

    // java.lang.Double.isNaN(D)Z
    static isNaN(value: number): boolean {
        return Number.isNaN(value);
    }

    // java.lang.Double.isInfinite()Z
    isInfinite(): boolean {
        return Math.abs(this.value) === Infinity;
    }

    // java.lang.Double.isInfinite(D)Z
    static isInfinite(value: number): boolean {
        return Math.abs(value) === Infinity;
    }

    // java.lang.Double.intValue()I
    override intValue(): number {
        return this.value | 0;
    }

    // java.lang.Double.longValue()J
    override longValue(): bigint {
        return BigInt(Math.trunc(this.value));
    }

    // java.lang.Double.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }

    // java.lang.Double.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

markInterfaces(Double, 'java/lang/Comparable');
Class.describe(Double, 'java.lang.Double', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});

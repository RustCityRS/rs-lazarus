// Copied by rs-lazarus from its std/src/java/lang/Float.ts into the Old School RuneScape (rev 157)
// client (built 2017-11-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { checkCast, compareFloatingPoint, markInterfaces, requireNonNull } from '../../jvm';
import { Class } from './Class';
import type { Comparable } from './Comparable';
import { Number as LangNumber } from './Number';
import { NumberFormatException } from './NumberFormatException';

const FLOAT_BITS_F32 = new Float32Array(1);
const FLOAT_BITS_I32 = new Int32Array(FLOAT_BITS_F32.buffer);

// java.lang.Float
export class Float extends LangNumber implements Comparable<Float> {
    // java.lang.Float.POSITIVE_INFINITY:F
    static readonly POSITIVE_INFINITY: number = Infinity;
    // java.lang.Float.NEGATIVE_INFINITY:F
    static readonly NEGATIVE_INFINITY: number = -Infinity;
    // java.lang.Float.NaN:F
    static readonly NaN: number = Number.NaN;
    // java.lang.Float.MAX_VALUE:F
    static readonly MAX_VALUE: number = 3.4028234663852886e38;
    // java.lang.Float.MIN_NORMAL:F
    static readonly MIN_NORMAL: number = 2 ** -126;
    // java.lang.Float.MIN_VALUE:F
    static readonly MIN_VALUE: number = 2 ** -149;
    // java.lang.Float.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('float');
    // java.lang.Float.value:F
    private readonly value: number;

    // java.lang.Float.<init>(F)V
    constructor(value: number = 0) {
        super();
        this.value = Math.fround(value);
    }

    // java.lang.Math.ulp(F)F
    static ulp(value: number): number {
        const bits = Float.floatToRawIntBits(value) & 0x7fffffff;
        const exponent = bits >>> 23;
        if (exponent === 255) {
            return Math.abs(value);
        }
        return exponent <= 23 ? Float.intBitsToFloat(1 << Math.max(0, exponent - 1)) : Float.intBitsToFloat((exponent - 23) << 23);
    }

    // java.lang.Float.valueOf(F)Ljava/lang/Float;
    static override valueOf(value: number): Float {
        return new Float(value);
    }

    // java.lang.Float.toString(F)Ljava/lang/String;
    static override toString(value: number): string {
        const f = Math.fround(value);
        if (!Number.isFinite(f)) {
            return String(f);
        }
        if (Object.is(f, -0)) {
            return '-0.0';
        }
        const abs = Math.abs(f);
        if (abs && (abs < 0.001 || abs >= 1e7)) {
            const [digits, exponent] = f.toExponential().split('e');
            return (digits.includes('.') ? digits : digits + '.0') + 'E' + Number(exponent);
        }
        return Number.isInteger(f) ? f + '.0' : String(f);
    }

    // java.lang.Float.parseFloat(Ljava/lang/String;)F
    static parseFloat(text: string | null): number {
        let value = requireNonNull(text).replace(/^[\x00-\x20]+|[\x00-\x20]+$/g, '');
        const negative = value[0] === '-';
        if (negative || value[0] === '+') {
            value = value.slice(1);
        }
        if (value === 'NaN') {
            return NaN;
        }
        if (value === 'Infinity') {
            return negative ? -Infinity : Infinity;
        }
        value = value.replace(/[fFdD]$/, '');
        let magnitude: number;
        if (/^0[xX]/.test(value)) {
            const hex = /^0x([a-f\d]+(?:\.[a-f\d]*)?|\.[a-f\d]+)p([+-]?\d+)$/i.exec(value);
            if (!hex) {
                throw new NumberFormatException(text);
            }
            const point = hex[1].indexOf('.');
            const fraction = point < 0 ? 0 : hex[1].length - point - 1;
            const digits = hex[1].replace('.', '').replace(/^0+/, '');
            // 48 leading bits cover all binary32 rounding boundaries. Preserve a sticky bit for the tail.
            const head = digits.slice(0, 12);
            const tail = digits.slice(12);
            const significand = parseInt(head, 16) + (/[^0]/.test(tail) ? 0.5 : 0);
            magnitude = digits.length ? Math.fround(significand * 2 ** (Number(hex[2]) + 4 * (tail.length - fraction))) : 0;
        } else {
            const decimal = /^(\d+(?:\.\d*)?|\.\d+)(?:[eE]([+-]?\d+))?$/.exec(value);
            if (!decimal) {
                throw new NumberFormatException(text);
            }
            const wide = Number(value);
            magnitude = Math.fround(wide);
            if (wide !== magnitude) {
                magnitude = Float.roundDecimal(wide, magnitude, decimal[1], Number(decimal[2] ?? 0));
            }
        }
        return negative ? -magnitude : magnitude;
    }

    // FloatingDecimal rounds the original decimal directly to binary32. A double rounded to
    // exactly halfway between two floats needs the original digits to break that apparent tie.
    private static roundDecimal(wide: number, rounded: number, mantissa: string, exponent: number): number {
        const bits = Float.floatToRawIntBits(rounded);
        const lowerBits = rounded > wide ? bits - 1 : bits;
        const lower = Float.intBitsToFloat(lowerBits);
        const upper = Float.intBitsToFloat(lowerBits + 1);
        const upperLimit = upper === Infinity ? 2 ** 128 : upper;
        if (wide !== (lower + upperLimit) / 2) {
            return rounded;
        }
        const binaryPower = Math.max(1, lowerBits >>> 23) - 151;
        const significand = BigInt(((lowerBits & 0x7fffff) + (lowerBits >= 0x800000 ? 0x800000 : 0)) * 2 + 1);
        const midpoint = binaryPower < 0 ? significand * 5n ** BigInt(-binaryPower) : significand << BigInt(binaryPower);
        const boundary = midpoint.toString();
        const point = mantissa.indexOf('.');
        const fraction = point < 0 ? 0 : mantissa.length - point - 1;
        const digits = mantissa.replace('.', '').replace(/^0+/, '');
        const difference = digits.length + exponent - fraction - (boundary.length + Math.min(0, binaryPower));
        if (difference !== 0) {
            return difference < 0 ? lower : upper;
        }
        const first = digits.replace(/0+$/, '');
        const second = boundary.replace(/0+$/, '');
        return first === second ? rounded : first < second ? lower : upper;
    }

    // java.lang.Float.compareTo(Ljava/lang/Float;)I
    // java.lang.Float.compareTo(Ljava/lang/Object;)I
    compareTo(other: Float | null): number {
        const value = requireNonNull(checkCast(other, Float)).value;
        return compareFloatingPoint(this.value, value);
    }

    // java.lang.Float.isNaN()Z
    isNaN(): boolean {
        return Number.isNaN(this.value);
    }

    // java.lang.Float.isInfinite()Z
    isInfinite(): boolean {
        return Math.abs(this.value) === Infinity;
    }

    // java.lang.Float.isNaN(F)Z
    static isNaN(value: number): boolean {
        return Number.isNaN(value);
    }

    // java.lang.Float.floatToRawIntBits(F)I
    static floatToRawIntBits(value: number): number {
        FLOAT_BITS_F32[0] = value;
        return FLOAT_BITS_I32[0] | 0;
    }

    // java.lang.Float.floatToIntBits(F)I
    static floatToIntBits(value: number): number {
        if (globalThis.Number.isNaN(value)) {
            return 0x7fc00000;
        }
        FLOAT_BITS_F32[0] = value;
        return FLOAT_BITS_I32[0] | 0;
    }

    // java.lang.Float.intBitsToFloat(I)F
    static intBitsToFloat(bits: number): number {
        FLOAT_BITS_I32[0] = bits | 0;
        return FLOAT_BITS_F32[0];
    }

    // java.lang.Float.intValue()I
    override intValue(): number {
        return this.value | 0;
    }

    // java.lang.Float.longValue()J
    override longValue(): bigint {
        return BigInt(Math.trunc(this.value));
    }

    // java.lang.Float.floatValue()F
    override floatValue(): number {
        return this.value;
    }

    // java.lang.Float.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

markInterfaces(Float, 'java/lang/Comparable');
Class.describe(Float, 'java.lang.Float', {
    superName: 'java.lang.Number',
    interfaces: ['java.lang.Comparable'],
});

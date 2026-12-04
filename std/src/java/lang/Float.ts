import { checkCast, compareFloatingPoint, markInterfaces, requireNonNull } from '../../jvm';
import { Class } from './Class';
import type { Comparable } from './Comparable';
import { Number as LangNumber } from './Number';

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

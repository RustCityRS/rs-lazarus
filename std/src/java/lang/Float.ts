import { Class } from './Class';
import { Number as LangNumber } from './Number';

const FLOAT_BITS_F32 = new Float32Array(1);
const FLOAT_BITS_I32 = new Int32Array(FLOAT_BITS_F32.buffer);

// java.lang.Float
export class Float extends LangNumber {
    // java.lang.Float.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('float');
    // java.lang.Float.isNaN(F)Z
    static isNaN(value: number): boolean {
        return Number.isNaN(value);
    }
    // java.lang.Float.value:F
    private readonly value: number;

    // java.lang.Float.<init>(F)V
    constructor(value: number = 0) {
        super();
        this.value = Math.fround(value);
    }

    // java.lang.Float.floatToRawIntBits(F)I
    static floatToRawIntBits(value: number): number {
        FLOAT_BITS_F32[0] = value;
        return FLOAT_BITS_I32[0] | 0;
    }

    // java.lang.Float.floatToIntBits(F)I
    static floatToIntBits(value: number): number {
        if (globalThis.Number.isNaN(value)) return 0x7fc00000;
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

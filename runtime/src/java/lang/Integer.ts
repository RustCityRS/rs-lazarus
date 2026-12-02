import { requireNonNull } from '../../jvm/arrays';
import { Class } from './Class';
import { Number as LangNumber } from './Number';
import { NumberFormatException } from './NumberFormatException';

// java.lang.Integer
export class Integer extends LangNumber {
    // java.lang.Integer.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('int');
    // java.lang.Integer.value:I
    private readonly value: number;

    // java.lang.Integer.<init>(I)V
    constructor(value: number = 0) {
        super();
        this.value = value | 0;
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

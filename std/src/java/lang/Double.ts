import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Double
export class Double extends LangNumber {
    // java.lang.Double.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('double');
    // java.lang.Double.value:D
    private readonly value: number;

    // java.lang.Double.<init>(D)V
    constructor(value: number = 0) {
        super();
        this.value = value;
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

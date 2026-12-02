import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Short
export class Short extends LangNumber {
    // java.lang.Short.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('short');
    // java.lang.Short.value:S
    private readonly value: number;

    // java.lang.Short.<init>(S)V
    constructor(value: number = 0) {
        super();
        this.value = (value << 16) >> 16;
    }

    // java.lang.Short.intValue()I
    override intValue(): number {
        return this.value;
    }
    // java.lang.Short.longValue()J
    override longValue(): bigint {
        return BigInt(this.value);
    }
    // java.lang.Short.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }
    // java.lang.Short.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

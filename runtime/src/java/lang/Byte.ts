import { Class } from './Class';
import { Number as LangNumber } from './Number';

// java.lang.Byte
export class Byte extends LangNumber {
    // java.lang.Byte.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('byte');
    // java.lang.Byte.value:B
    private readonly value: number;

    // java.lang.Byte.<init>(B)V
    constructor(value: number = 0) {
        super();
        this.value = (value << 24) >> 24;
    }

    // java.lang.Byte.intValue()I
    override intValue(): number {
        return this.value;
    }
    // java.lang.Byte.longValue()J
    override longValue(): bigint {
        return BigInt(this.value);
    }
    // java.lang.Byte.floatValue()F
    override floatValue(): number {
        return Math.fround(this.value);
    }
    // java.lang.Byte.doubleValue()D
    override doubleValue(): number {
        return this.value;
    }
}

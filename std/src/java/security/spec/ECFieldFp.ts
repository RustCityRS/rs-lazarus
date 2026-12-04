import { BigInteger } from '../../math/BigInteger';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { NullPointerException } from '../../lang/NullPointerException';

// java.security.spec.ECFieldFp
export class ECFieldFp {
    private readonly p: BigInteger;

    // java.security.spec.ECFieldFp.<init>(Ljava/math/BigInteger;)V
    constructor(p: BigInteger | null) {
        if (!p) {
            throw new NullPointerException();
        }
        if (p.signum() <= 0) {
            throw new IllegalArgumentException('p is not positive');
        }
        this.p = p;
    }

    // java.security.spec.ECFieldFp.getP()Ljava/math/BigInteger;
    getP(): BigInteger {
        return this.p;
    }

    // java.security.spec.ECFieldFp.getFieldSize()I
    getFieldSize(): number {
        return this.p.bitLength();
    }

    // java.security.spec.ECFieldFp.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return other instanceof ECFieldFp && this.p.equals(other.p);
    }

    // java.security.spec.ECFieldFp.hashCode()I
    hashCode(): number {
        return this.p.hashCode();
    }
}

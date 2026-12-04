import type { BigInteger } from '../../../java/math/BigInteger';

// javax.crypto.spec.DHParameterSpec
export class DHParameterSpec {
    // javax.crypto.spec.DHParameterSpec.<init>(Ljava/math/BigInteger;Ljava/math/BigInteger;I)V
    constructor(private readonly p: BigInteger | null, private readonly g: BigInteger | null, private readonly l = 0) {
    }

    // javax.crypto.spec.DHParameterSpec.getP()Ljava/math/BigInteger;
    getP(): BigInteger | null {
        return this.p;
    }

    // javax.crypto.spec.DHParameterSpec.getG()Ljava/math/BigInteger;
    getG(): BigInteger | null {
        return this.g;
    }

    // javax.crypto.spec.DHParameterSpec.getL()I
    getL(): number {
        return this.l;
    }
}

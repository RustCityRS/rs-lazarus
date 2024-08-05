// Copied by rs-lazarus from its std/src/javax/crypto/spec/DHParameterSpec.ts into the Old School
// RuneScape (rev 224) client (built 2024-08-05), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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

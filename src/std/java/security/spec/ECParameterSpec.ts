// Copied by rs-lazarus from its std/src/java/security/spec/ECParameterSpec.ts into the Old School
// RuneScape (rev 203) client (built 2022-01-29), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { EllipticCurve } from './EllipticCurve';
import type { ECPoint } from './ECPoint';
import type { BigInteger } from '../../math/BigInteger';
import { NullPointerException } from '../../lang/NullPointerException';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';

// java.security.spec.ECParameterSpec
export class ECParameterSpec {
    private curve!: EllipticCurve;
    private generator!: ECPoint;
    private order!: BigInteger;
    private cofactor!: number;

    // java.security.spec.ECParameterSpec.<init>(Ljava/security/spec/EllipticCurve;Ljava/security/spec/ECPoint;Ljava/math/BigInteger;I)V
    constructor(curve?: EllipticCurve | null, generator: ECPoint | null = null, order: BigInteger | null = null, cofactor = 0) {
        // Generated subclasses allocate first and run the selected Java constructor through $jdkInit.
        if (curve !== undefined) {
            this.$jdkInit(curve, generator, order, cofactor);
        }
    }

    // java.security.spec.ECParameterSpec.<init>(Ljava/security/spec/EllipticCurve;Ljava/security/spec/ECPoint;Ljava/math/BigInteger;I)V
    $jdkInit(curve: EllipticCurve | null, generator: ECPoint | null, order: BigInteger | null, cofactor: number): void {
        if (!curve || !generator || !order) {
            throw new NullPointerException();
        }
        if (cofactor <= 0 || order.signum() <= 0) {
            throw new IllegalArgumentException();
        }
        this.curve = curve;
        this.generator = generator;
        this.order = order;
        this.cofactor = cofactor;
    }

    // java.security.spec.ECParameterSpec.getCurve()Ljava/security/spec/EllipticCurve;
    getCurve(): EllipticCurve {
        return this.curve;
    }

    // java.security.spec.ECParameterSpec.getGenerator()Ljava/security/spec/ECPoint;
    getGenerator(): ECPoint {
        return this.generator;
    }

    // java.security.spec.ECParameterSpec.getOrder()Ljava/math/BigInteger;
    getOrder(): BigInteger {
        return this.order;
    }

    // java.security.spec.ECParameterSpec.getCofactor()I
    getCofactor(): number {
        return this.cofactor;
    }
}

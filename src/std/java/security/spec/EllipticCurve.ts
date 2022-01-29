// Copied by rs-lazarus from its std/src/java/security/spec/EllipticCurve.ts into the Old School
// RuneScape (rev 203) client (built 2022-01-29), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { ECField } from './ECField';
import { ECFieldF2m } from './ECFieldF2m';
import { ECFieldFp } from './ECFieldFp';
import { BigInteger } from '../../math/BigInteger';
import { NullPointerException } from '../../lang/NullPointerException';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';

// java.security.spec.EllipticCurve
export class EllipticCurve {
    private readonly field: ECField;
    private readonly a: BigInteger;
    private readonly b: BigInteger;
    private readonly seed: Int8Array | null;

    // java.security.spec.EllipticCurve.<init>(Ljava/security/spec/ECField;Ljava/math/BigInteger;Ljava/math/BigInteger;[B)V
    constructor(field: ECField | null, a: BigInteger | null, b: BigInteger | null, seed: Int8Array | null = null) {
        if (!field || !a || !b) {
            throw new NullPointerException();
        }
        for (const coefficient of [a, b]) {
            if (field instanceof ECFieldFp && (coefficient.signum() < 0 || coefficient.compareTo(field.getP()) >= 0)
                || field instanceof ECFieldF2m && coefficient.bitLength() > field.getM()) {
                throw new IllegalArgumentException('Coefficient outside field');
            }
        }
        this.field = field;
        this.a = a;
        this.b = b;
        this.seed = seed?.slice() ?? null;
    }

    // java.security.spec.EllipticCurve.getA()Ljava/math/BigInteger;
    getA(): BigInteger {
        return this.a;
    }

    // java.security.spec.EllipticCurve.getB()Ljava/math/BigInteger;
    getB(): BigInteger {
        return this.b;
    }

    // java.security.spec.EllipticCurve.getField()Ljava/security/spec/ECField;
    getField(): ECField {
        return this.field;
    }

    // java.security.spec.EllipticCurve.getSeed()[B
    getSeed(): Int8Array | null {
        return this.seed?.slice() ?? null;
    }
}

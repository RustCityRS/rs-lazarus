// Copied by rs-lazarus from its std/src/java/security/spec/ECPoint.ts into the Old School RuneScape
// (rev 217) client (built 2023-09-08), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { BigInteger } from '../../math/BigInteger';
import { NullPointerException } from '../../lang/NullPointerException';

// java.security.spec.ECPoint
export class ECPoint {
    // java.security.spec.ECPoint.POINT_INFINITY:Ljava/security/spec/ECPoint;
    static readonly POINT_INFINITY = new ECPoint();

    // java.security.spec.ECPoint.<init>(Ljava/math/BigInteger;Ljava/math/BigInteger;)V
    constructor(private readonly x: BigInteger | null = null, private readonly y: BigInteger | null = null) {
        if (arguments.length && (x === null || y === null)) {
            throw new NullPointerException();
        }
    }

    // java.security.spec.ECPoint.getAffineX()Ljava/math/BigInteger;
    getAffineX(): BigInteger | null {
        return this.x;
    }

    // java.security.spec.ECPoint.getAffineY()Ljava/math/BigInteger;
    getAffineY(): BigInteger | null {
        return this.y;
    }

    // java.security.spec.ECPoint.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return this === other || other instanceof ECPoint && this.x !== null && this.x.equals(other.x) && this.y!.equals(other.y);
    }
}

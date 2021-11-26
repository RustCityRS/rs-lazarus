// Copied by rs-lazarus from its std/src/java/security/spec/ECFieldF2m.ts into the Old School
// RuneScape (rev 202) client (built 2021-11-26), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { BigInteger } from '../../math/BigInteger';
import { IllegalArgumentException } from '../../lang/IllegalArgumentException';
import { NullPointerException } from '../../lang/NullPointerException';

// java.security.spec.ECFieldF2m
export class ECFieldF2m {
    private readonly terms: Int32Array | null;
    private readonly polynomial: BigInteger | null;

    // java.security.spec.ECFieldF2m.<init>(I)V
    // java.security.spec.ECFieldF2m.<init>(I[I)V
    constructor(private readonly m: number, terms?: Int32Array | null) {
        if (m <= 0) {
            throw new IllegalArgumentException('m is not positive');
        }
        if (terms === null) {
            throw new NullPointerException();
        }
        this.terms = terms?.slice() ?? null;
        if (terms === undefined) {
            this.polynomial = null;
            return;
        }
        if (terms.length !== 1 && terms.length !== 3) {
            throw new IllegalArgumentException('Invalid midterms');
        }
        let upper = m;
        let polynomial = BigInteger.ONE.setBit(m);
        for (const term of terms) {
            if (term <= 0 || term >= upper) {
                throw new IllegalArgumentException('Invalid midterms');
            }
            polynomial = polynomial.setBit(term);
            upper = term;
        }
        this.polynomial = polynomial;
    }

    // java.security.spec.ECFieldF2m.getM()I
    getM(): number {
        return this.m;
    }

    // java.security.spec.ECFieldF2m.getFieldSize()I
    getFieldSize(): number {
        return this.m;
    }

    // java.security.spec.ECFieldF2m.getMidTermsOfReductionPolynomial()[I
    getMidTermsOfReductionPolynomial(): Int32Array | null {
        return this.terms?.slice() ?? null;
    }

    // java.security.spec.ECFieldF2m.getReductionPolynomial()Ljava/math/BigInteger;
    getReductionPolynomial(): BigInteger | null {
        return this.polynomial;
    }

    // java.security.spec.ECFieldF2m.equals(Ljava/lang/Object;)Z
    equals(other: unknown): boolean {
        return other instanceof ECFieldF2m && other.m === this.m && (this.polynomial?.equals(other.polynomial) ?? other.polynomial === null);
    }
}

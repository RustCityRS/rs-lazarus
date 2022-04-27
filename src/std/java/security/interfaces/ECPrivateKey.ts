// Copied by rs-lazarus from its std/src/java/security/interfaces/ECPrivateKey.ts into the Old
// School RuneScape (rev 205) client (built 2022-04-27), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { interfaceToken } from '../../../jvm';
import type { PrivateKey } from '../PrivateKey';
import type { ECParameterSpec } from '../spec/ECParameterSpec';
import type { BigInteger } from '../../math/BigInteger';

// java.security.interfaces.ECPrivateKey
export interface ECPrivateKey extends PrivateKey {
    // java.security.interfaces.ECPrivateKey.getParams()Ljava/security/spec/ECParameterSpec;
    getParams(): ECParameterSpec | null;

    // java.security.interfaces.ECPrivateKey.getS()Ljava/math/BigInteger;
    getS(): BigInteger | null;
}

// Runtime identity of java.security.interfaces.ECPrivateKey.
export const ECPrivateKey = interfaceToken<ECPrivateKey>('java/security/interfaces/ECPrivateKey');

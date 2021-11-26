// Copied by rs-lazarus from its std/src/java/security/interfaces/ECPublicKey.ts into the Old School
// RuneScape (rev 202) client (built 2021-11-26), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { interfaceToken } from '../../../jvm';
import type { PublicKey } from '../PublicKey';
import type { ECParameterSpec } from '../spec/ECParameterSpec';
import type { ECPoint } from '../spec/ECPoint';

// java.security.interfaces.ECPublicKey
export interface ECPublicKey extends PublicKey {
    // java.security.interfaces.ECPublicKey.getParams()Ljava/security/spec/ECParameterSpec;
    getParams(): ECParameterSpec | null;

    // java.security.interfaces.ECPublicKey.getW()Ljava/security/spec/ECPoint;
    getW(): ECPoint | null;
}

// Runtime identity of java.security.interfaces.ECPublicKey.
export const ECPublicKey = interfaceToken<ECPublicKey>('java/security/interfaces/ECPublicKey');

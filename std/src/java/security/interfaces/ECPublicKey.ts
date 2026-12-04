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

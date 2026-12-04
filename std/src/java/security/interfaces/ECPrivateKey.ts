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

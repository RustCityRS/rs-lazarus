// Copied by rs-lazarus from its std/src/java/security/MessageDigest.ts into the Old School
// RuneScape (rev 193) client (built 2020-11-24), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Sha256 } from '../../jvm/sha256';
import { NoSuchAlgorithmException } from './NoSuchAlgorithmException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.security.MessageDigest
export class MessageDigest {
    private readonly input = new Sha256();

    // java.security.MessageDigest.getInstance(Ljava/lang/String;)Ljava/security/MessageDigest;
    static getInstance(algorithm: string | null): MessageDigest {
        if (algorithm === null) {
            throw new NullPointerException();
        }
        if (!/^SHA-?256$/i.test(algorithm)) {
            throw new NoSuchAlgorithmException(algorithm);
        }
        return new MessageDigest();
    }

    // java.security.MessageDigest.update([B)V
    // java.security.MessageDigest.update(B)V
    // java.security.MessageDigest.update([BII)V
    update(input: Int8Array | number | null, offset = 0, length?: number): void {
        if (typeof input === 'number') {
            this.input.updateByte(input);
            return;
        }
        if (input === null) {
            throw new NullPointerException();
        }
        const n = length ?? input.length;
        if (offset < 0 || n < 0 || offset > input.length - n) {
            throw new IllegalArgumentException('Invalid input range');
        }
        this.input.update(input, offset, n);
    }

    // java.security.MessageDigest.reset()V
    reset(): void {
        this.input.reset();
    }

    // java.security.MessageDigest.digest()[B
    // java.security.MessageDigest.digest([B)[B
    digest(input?: Int8Array | null): Int8Array {
        if (input !== undefined) {
            this.update(input);
        }
        return this.input.digest();
    }
}

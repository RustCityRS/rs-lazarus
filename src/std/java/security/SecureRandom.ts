// Copied by rs-lazarus from its std/src/java/security/SecureRandom.ts into the Old School RuneScape
// (rev 194) client (built 2021-02-05), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { Random } from '../util/Random';
import { NullPointerException } from '../lang/NullPointerException';

// java.security.SecureRandom
export class SecureRandom extends Random {
    // java.security.SecureRandom.nextBytes([B)V
    override nextBytes(bytes: Int8Array | null): void {
        if (bytes === null) {
            throw new NullPointerException();
        }
        const buffer = bytes.buffer;
        if (buffer instanceof ArrayBuffer) {
            for (let i = 0; i < bytes.length; i += 65536) {
                crypto.getRandomValues(new Int8Array(buffer, bytes.byteOffset + i, Math.min(65536, bytes.length - i)));
            }
        } else {
            const block = new Int8Array(Math.min(65536, bytes.length));
            for (let i = 0; i < bytes.length; i += block.length) {
                crypto.getRandomValues(block);
                bytes.set(block.subarray(0, Math.min(block.length, bytes.length - i)), i);
            }
        }
    }

    // java.security.SecureRandom.next(I)I
    protected override next(bits: number): number {
        return (crypto.getRandomValues(new Uint32Array(1))[0] >>> (32 - bits)) | 0;
    }
}

// Copied by rs-lazarus from its std/src/java/security/cert/CertificateFactory.ts into the Old
// School RuneScape (rev 226) client (built 2024-10-09), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { InputStream } from '../../io/InputStream';
import { Certificate } from './Certificate';
import { CertificateException } from './CertificateException';

// java.security.cert.CertificateFactory
export class CertificateFactory {
    // java.security.cert.CertificateFactory.getInstance(Ljava/lang/String;)Ljava/security/cert/CertificateFactory;
    static getInstance(type: string | null): CertificateFactory {
        if (!type || !/^X\.?509$/i.test(type)) {
            throw new CertificateException('Unavailable certificate type: ' + type);
        }
        return new CertificateFactory();
    }

    // java.security.cert.CertificateFactory.generateCertificate(Ljava/io/InputStream;)Ljava/security/cert/Certificate;
    async generateCertificate(input: InputStream | null): Promise<Certificate> {
        if (!input) {
            throw new CertificateException('Missing input stream');
        }
        try {
            let first = await input.read();
            while (first === 10 || first === 13 || first === 32 || first === 9) {
                first = await input.read();
            }
            let der: Int8Array;
            if (first === 0x30) {
                const prefix = [first, await input.read()];
                let size = prefix[1];
                if (size >= 128) {
                    const count = size & 127;
                    if (!count || count > 4) {
                        throw new CertificateException('Invalid DER length');
                    }
                    size = 0;
                    for (let i = 0; i < count; i++) {
                        const byte = await input.read();
                        if (byte < 0) {
                            throw new CertificateException('Truncated certificate');
                        }
                        prefix.push(byte);
                        size = size * 256 + byte;
                    }
                }
                if (size < 0) {
                    throw new CertificateException('Truncated certificate');
                }
                // Grow with the input so a corrupt length cannot allocate an arbitrarily large array.
                const chunks = [Int8Array.from(prefix)];
                let left = size;
                while (left) {
                    const chunk = new Int8Array(Math.min(left, 8192));
                    let pos = 0;
                    while (pos < chunk.length) {
                        const n = await input.read(chunk, pos, chunk.length - pos);
                        if (n <= 0) {
                            throw new CertificateException('Truncated certificate');
                        }
                        pos += n;
                    }
                    chunks.push(chunk);
                    left -= chunk.length;
                }
                der = new Int8Array(prefix.length + size);
                let pos = 0;
                for (const chunk of chunks) {
                    der.set(chunk, pos);
                    pos += chunk.length;
                }
            } else {
                let line = first < 0 ? '' : String.fromCharCode(first);
                let data = '';
                let begin = false;
                for (;;) {
                    const ch = await input.read();
                    if (ch >= 0 && ch !== 10) {
                        line += String.fromCharCode(ch);
                        continue;
                    }
                    const text = line.trim();
                    if (!begin && text === '-----BEGIN CERTIFICATE-----') {
                        begin = true;
                    } else if (begin && text === '-----END CERTIFICATE-----') {
                        break;
                    } else if (begin) {
                        data += text;
                    }
                    if (ch < 0) {
                        throw new CertificateException('Incomplete PEM certificate');
                    }
                    line = '';
                }
                der = Int8Array.from(atob(data), ch => ch.charCodeAt(0));
            }
            checkCertificate(new Uint8Array(der.buffer, der.byteOffset, der.length));
            return new EncodedCertificate(der);
        } catch (e) {
            throw e instanceof CertificateException ? e : new CertificateException(String(e));
        }
    }
}

// java.security.cert.Certificate as returned by the browser X.509 factory.
class EncodedCertificate extends Certificate {
    // Stores the DER representation returned by java.security.cert.Certificate.getEncoded()[B.
    constructor(private readonly der: Int8Array) {
        super('X.509');
    }

    // java.security.cert.Certificate.getEncoded()[B
    override getEncoded(): Int8Array {
        return this.der.slice();
    }
}

// Decode the Certificate and TBSCertificate envelopes. Parsing a certificate never establishes trust.
function checkCertificate(der: Uint8Array): void {
    let pos = 0;
    function read(tag: number, limit: number): number {
        if (pos + 2 > limit || der[pos++] !== tag) {
            throw new CertificateException('Invalid certificate field');
        }
        let length = der[pos++];
        if (length >= 128) {
            const count = length - 128;
            if (!count || count > 4 || pos + count > limit || !der[pos]) {
                throw new CertificateException('Invalid DER length');
            }
            length = 0;
            for (let i = 0; i < count; i++) {
                length = length * 256 + der[pos++];
            }
            if (length < 128) {
                throw new CertificateException('Non-minimal DER length');
            }
        }
        if (pos + length > limit) {
            throw new CertificateException('Truncated certificate');
        }
        return pos + length;
    }
    const outer = read(0x30, der.length);
    if (outer !== der.length) {
        throw new CertificateException('Trailing certificate data');
    }
    const tbs = read(0x30, outer);
    if (der[pos] === 0xa0) {
        pos = read(0xa0, tbs);
    }
    pos = read(2, tbs);
    for (let i = 0; i < 5; i++) {
        pos = read(0x30, tbs);
    } // signature, issuer, validity, subject, public key
    while (pos < tbs && [0x81, 0x82, 0xa3].includes(der[pos])) {
        pos = read(der[pos], tbs);
    }
    if (pos !== tbs) {
        throw new CertificateException('Invalid TBSCertificate');
    }
    const algorithm = read(0x30, outer);
    pos = read(6, algorithm);
    if (pos < algorithm) {
        pos = read(der[pos], algorithm);
    }
    if (pos !== algorithm) {
        throw new CertificateException('Invalid signature algorithm');
    }
    const signature = read(3, outer);
    if (signature !== outer || pos >= signature || der[pos] > 7) {
        throw new CertificateException('Invalid signature');
    }
}

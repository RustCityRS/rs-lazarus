// Copied by rs-lazarus from its std/src/java/net/URLEncoder.ts into the Old School RuneScape (rev
// 207) client (built 2022-08-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { javaUtf8Bytes } from '../../jvm/utf8';
import { NullPointerException } from '../lang/NullPointerException';
import { UnsupportedEncodingException } from '../io/UnsupportedEncodingException';

// java.net.URLEncoder
export class URLEncoder {
    // java.net.URLEncoder.encode(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;
    static encode(value: string | null, encoding: string | null): string {
        if (value === null || encoding === null) {
            throw new NullPointerException();
        }
        const name = encoding.toUpperCase();
        if (!['UTF-8', 'UTF8', 'US-ASCII', 'ISO-8859-1'].includes(name)) {
            throw new UnsupportedEncodingException(encoding);
        }
        return value.replace(/[^a-zA-Z0-9.*_\-]+/gu, run => {
            let encoded = '';
            for (const ch of run) {
                if (ch === ' ') {
                    encoded += '+';
                    continue;
                }
                const code = ch.codePointAt(0)!;
                const bytes = name.startsWith('UTF') ? javaUtf8Bytes(ch) : [code <= (name === 'US-ASCII' ? 127 : 255) ? code : 63];
                for (const byte of bytes) {
                    encoded += '%' + byte.toString(16).toUpperCase().padStart(2, '0');
                }
            }
            return encoded;
        });
    }
}

// Copied by rs-lazarus from its std/src/java/lang/StringIndexOutOfBoundsException.ts into the Old
// School RuneScape (rev 231) client (built 2025-06-10), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IndexOutOfBoundsException } from './IndexOutOfBoundsException';

// java.lang.StringIndexOutOfBoundsException
export class StringIndexOutOfBoundsException extends IndexOutOfBoundsException {
    // java.lang.StringIndexOutOfBoundsException.<init>()V, (I)V, (Ljava/lang/String;)V
    constructor(detail?: number | string | null) {
        super(typeof detail === 'number' ? 'String index out of range: ' + (detail | 0) : detail);
    }
}

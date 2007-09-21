// Copied by rs-lazarus from its std/src/java/nio/ReadOnlyBufferException.ts into the RuneScape 2
// (rev 472) client (built 2007-09-21), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';

// java.nio.ReadOnlyBufferException
export default class ReadOnlyBufferException extends UnsupportedOperationException {
    // java.nio.ReadOnlyBufferException.<init>()V
    constructor() {
        super();
    }
}

export { ReadOnlyBufferException };

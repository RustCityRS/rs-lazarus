// Copied by rs-lazarus from its std/src/java/nio/BufferOverflowException.ts into the Old School
// RuneScape (rev 214) client (built 2023-06-01), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { RuntimeException } from '../lang/RuntimeException';

// java.nio.BufferOverflowException
export default class BufferOverflowException extends RuntimeException {
    // java.nio.BufferOverflowException.<init>()V
    constructor() {
        super();
    }
}

export { BufferOverflowException };

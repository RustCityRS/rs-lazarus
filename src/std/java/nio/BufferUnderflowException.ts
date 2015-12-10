// Copied by rs-lazarus from its std/src/java/nio/BufferUnderflowException.ts into the Old School
// RuneScape (rev 103) client (built 2015-12-10), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { RuntimeException } from '../lang/RuntimeException';

// java.nio.BufferUnderflowException
export default class BufferUnderflowException extends RuntimeException {
    // java.nio.BufferUnderflowException.<init>()V
    constructor() {
        super();
    }
}

export { BufferUnderflowException };

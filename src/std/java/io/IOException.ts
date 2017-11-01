// Copied by rs-lazarus from its std/src/java/io/IOException.ts into the Old School RuneScape (rev
// 157) client (built 2017-11-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../lang/Exception';
import type { Throwable } from '../lang/Throwable';

// java.io.IOException
export class IOException extends Exception {
    // java.io.IOException.<init>(Ljava/lang/String;)V
    // java.io.IOException.<init>(Ljava/lang/Throwable;)V
    // java.io.IOException.<init>(Ljava/lang/String;Ljava/lang/Throwable;)V
    constructor(message?: string | Throwable | null, cause?: Throwable | null) {
        super(message ?? undefined, cause);
        this.name = 'IOException';
    }
}

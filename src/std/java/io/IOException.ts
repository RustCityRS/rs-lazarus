// Copied by rs-lazarus from its std/src/java/io/IOException.ts into the RuneScape 245.2 client
// (built 2004-07-13), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../lang/Exception';
import type { Throwable } from '../lang/Throwable';

// java.io.IOException
export class IOException extends Exception {
    // java.io.IOException.<init>(Ljava/lang/String;)V
    // java.io.IOException.<init>(Ljava/lang/Throwable;)V
    constructor(message?: string | Throwable | null) {
        super(message ?? undefined);
        this.name = 'IOException';
    }
}

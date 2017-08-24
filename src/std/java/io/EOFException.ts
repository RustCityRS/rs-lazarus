// Copied by rs-lazarus from its std/src/java/io/EOFException.ts into the Old School RuneScape (rev
// 154) client (built 2017-08-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from './IOException';

// java.io.EOFException
export class EOFException extends IOException {
    // java.io.EOFException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'EOFException';
    }
}

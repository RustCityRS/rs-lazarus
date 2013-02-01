// Copied by rs-lazarus from its std/src/java/io/FileNotFoundException.ts into the RuneScape 2 (rev
// 748) client (built 2013-02-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from './IOException';

// java.io.FileNotFoundException
export class FileNotFoundException extends IOException {
    // java.io.FileNotFoundException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message);
        this.name = 'FileNotFoundException';
    }
}

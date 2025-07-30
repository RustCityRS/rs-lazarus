// Copied by rs-lazarus from its std/src/java/util/zip/DataFormatException.ts into the Old School
// RuneScape (rev 232) client (built 2025-07-30), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../../lang/Exception';

// java.util.zip.DataFormatException
export class DataFormatException extends Exception {
    // java.util.zip.DataFormatException.<init>()V
    // java.util.zip.DataFormatException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'DataFormatException';
    }
}

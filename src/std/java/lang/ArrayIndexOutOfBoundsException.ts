// Copied by rs-lazarus from its std/src/java/lang/ArrayIndexOutOfBoundsException.ts into the Old
// School RuneScape (rev 162) client (built 2018-01-30), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IndexOutOfBoundsException } from './IndexOutOfBoundsException';

// java.lang.ArrayIndexOutOfBoundsException
export class ArrayIndexOutOfBoundsException extends IndexOutOfBoundsException {
    // java.lang.ArrayIndexOutOfBoundsException.<init>(Ljava/lang/String;)V
    // java.lang.ArrayIndexOutOfBoundsException.<init>(I)V
    constructor(message?: string | number | null) {
        super(typeof message === 'number' ? String(message | 0) : message);
    }
}

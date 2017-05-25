// Copied by rs-lazarus from its std/src/java/net/MalformedURLException.ts into the Old School
// RuneScape (rev 142) client (built 2017-05-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../io/IOException';

// java.net.MalformedURLException
export class MalformedURLException extends IOException {
    // java.net.MalformedURLException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message);
        this.name = 'MalformedURLException';
    }
}

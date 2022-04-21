// Copied by rs-lazarus from its std/src/java/util/MissingResourceException.ts into the Old School
// RuneScape (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { RuntimeException } from '../lang/RuntimeException';

// java.util.MissingResourceException
export class MissingResourceException extends RuntimeException {
    private readonly className: string | null;
    private readonly key: string | null;

    // java.util.MissingResourceException.<init>(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V
    constructor(message: string | null = null, className: string | null = null, key: string | null = null) {
        super(message);
        this.name = 'MissingResourceException';
        this.className = className;
        this.key = key;
    }

    // java.util.MissingResourceException.getClassName()Ljava/lang/String;
    getClassName(): string | null {
        return this.className;
    }

    // java.util.MissingResourceException.getKey()Ljava/lang/String;
    getKey(): string | null {
        return this.key;
    }
}

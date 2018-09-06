// Copied by rs-lazarus from its std/src/java/net/URISyntaxException.ts into the Old School
// RuneScape (rev 175) client (built 2018-09-06), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../lang/Exception';

// java.net.URISyntaxException
export class URISyntaxException extends Exception {
    private readonly input: string;
    private readonly reason: string;

    // java.net.URISyntaxException.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(input: string | null, reason: string | null) {
        super((reason ?? '') + ': ' + (input ?? ''));
        this.input = input ?? '';
        this.reason = reason ?? '';
    }

    // java.net.URISyntaxException.getInput()Ljava/lang/String;
    getInput(): string {
        return this.input;
    }

    // java.net.URISyntaxException.getReason()Ljava/lang/String;
    getReason(): string {
        return this.reason;
    }
}

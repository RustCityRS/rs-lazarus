// Copied by rs-lazarus from its std/src/java/text/ParseException.ts into the Old School RuneScape
// (rev 205) client (built 2022-04-27), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { Exception } from '../lang/Exception';

// java.text.ParseException
export class ParseException extends Exception {
    // java.text.ParseException.<init>(Ljava/lang/String;I)V
    constructor(message: string | null, private readonly offset: number) {
        super(message);
    }

    // java.text.ParseException.getErrorOffset()I
    getErrorOffset(): number {
        return this.offset;
    }
}

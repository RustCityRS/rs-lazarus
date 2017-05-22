// Copied by rs-lazarus from its std/src/java/nio/InvalidMarkException.ts into the Old School
// RuneScape (rev 141) client (built 2017-05-22), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.nio.InvalidMarkException (an IllegalStateException, so a RuntimeException): reset() found no mark.
export default class InvalidMarkException extends Error {
    // java.nio.InvalidMarkException.<init>()V
    constructor() {
        super('InvalidMarkException');
        this.name = 'InvalidMarkException';
    }
}

export { InvalidMarkException };

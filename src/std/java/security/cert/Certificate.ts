// Copied by rs-lazarus from its std/src/java/security/cert/Certificate.ts into the Old School
// RuneScape (rev 217) client (built 2023-09-08), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.security.cert.Certificate
export abstract class Certificate {
    // java.security.cert.Certificate.<init>(Ljava/lang/String;)V
    protected constructor(private readonly type: string) {
    }

    // java.security.cert.Certificate.getType()Ljava/lang/String;
    getType(): string {
        return this.type;
    }

    // java.security.cert.Certificate.getEncoded()[B
    abstract getEncoded(): Int8Array;
}

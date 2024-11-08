// Copied by rs-lazarus from its std/src/java/lang/Package.ts into the Old School RuneScape (rev
// 227) client (built 2024-11-08), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.lang.Package
export class Package {
    // java.lang.Package.<init>
    constructor(private readonly name: string) {
    }

    // java.lang.Package.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }
}

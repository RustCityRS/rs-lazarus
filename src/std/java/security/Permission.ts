// Copied by rs-lazarus from its std/src/java/security/Permission.ts into the Old School RuneScape
// (rev 106) client (built 2016-01-21), decompiled to TypeScript on 2026-12-25. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// java.security.Permission
export abstract class Permission {
    // java.security.Permission.<init>(Ljava/lang/String;)V
    protected constructor(protected permissionName: string | null = null) {}

    // java.security.Permission.getName()Ljava/lang/String;
    getName(): string | null {
        return this.permissionName;
    }
}

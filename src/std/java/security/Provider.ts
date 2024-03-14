// Copied by rs-lazarus from its std/src/java/security/Provider.ts into the Old School RuneScape
// (rev 221) client (built 2024-03-14), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { Hashtable } from '../util/Hashtable';

// java.security.Provider
export class Provider extends Hashtable {
    private providerName = '';
    private versionNumber = 0;
    private info = '';

    // java.security.Provider.<init>(Ljava/lang/String;DLjava/lang/String;)V
    constructor(name?: string | null, version = 0, info: string | null = null) {
        super();
        if (name !== undefined) {
            this.$jdkInit(name, version, info);
        }
    }

    // java.security.Provider.<init>(Ljava/lang/String;DLjava/lang/String;)V
    $jdkInit(name: string | null, version: number, info: string | null): void {
        this.providerName = String(name);
        this.versionNumber = version;
        this.info = String(info);
        this.put('Provider.id name', this.providerName);
        this.put('Provider.id version', Number.isInteger(version) ? version.toFixed(1) : String(version));
        this.put('Provider.id info', this.info);
        this.put('Provider.id className', this.constructor.name);
    }

    // java.security.Provider.getName()Ljava/lang/String;
    getName(): string {
        return this.providerName;
    }

    // java.security.Provider.getVersion()D
    getVersion(): number {
        return this.versionNumber;
    }

    // java.security.Provider.getInfo()Ljava/lang/String;
    getInfo(): string {
        return this.info;
    }
}

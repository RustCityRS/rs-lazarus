// Copied by rs-lazarus from its std/src/java/net/URI.ts into the Old School RuneScape (rev 194)
// client (built 2021-02-05), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { URISyntaxException } from './URISyntaxException';

// java.net.URI
export class URI {
    private readonly str: string;
    private readonly scheme: string | null;
    private readonly host: string | null;
    private readonly port: number;

    // java.net.URI.<init>(Ljava/lang/String;)V
    constructor(str: string | null) {
        if (str === null) {
            throw new TypeError('NullPointerException');
        }
        if (/[\s"<>\\^`{|}]/.test(str)) {
            throw new URISyntaxException(str, 'Illegal character in URI');
        }
        this.str = str;
        const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):/.exec(str);
        this.scheme = scheme ? scheme[1] : null;
        let host: string | null = null;
        let port = -1;
        if (this.scheme !== null && str.startsWith(this.scheme + '://')) {
            try {
                const parsed = new globalThis.URL(str);
                host = parsed.hostname || null;
                port = parsed.port ? Number.parseInt(parsed.port, 10) | 0 : -1;
            } catch {
                throw new URISyntaxException(str, 'Illegal authority in URI');
            }
        }
        this.host = host;
        this.port = port;
    }

    // java.net.URI.getScheme()Ljava/lang/String;
    getScheme(): string | null {
        return this.scheme;
    }

    // java.net.URI.getHost()Ljava/lang/String;
    getHost(): string | null {
        return this.host;
    }

    // java.net.URI.getPort()I
    getPort(): number {
        return this.port;
    }

    // java.net.URI.toString()Ljava/lang/String;
    toString(): string {
        return this.str;
    }
}

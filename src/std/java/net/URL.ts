// Copied by rs-lazarus from its std/src/java/net/URL.ts into the Old School RuneScape (rev 113)
// client (built 2016-04-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { URLConnection } from './URLConnection';
import { HttpURLConnection } from './HttpURLConnection';
import { HttpsURLConnection } from '../../javax/net/ssl/HttpsURLConnection';
import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import type { InputStream } from '../io/InputStream';
import { IOException } from '../io/IOException';
import { NullPointerException } from '../lang/NullPointerException';
import { MalformedURLException } from './MalformedURLException';

// java.net.URL
export class URL {
    readonly href: string;
    private readonly explicitHost?: string | null;

    // java.net.URL.<init>(Ljava/lang/String;)V
    // java.net.URL.<init>(Ljava/net/URL;Ljava/lang/String;)V
    // java.net.URL.<init>(Ljava/lang/String;Ljava/lang/String;ILjava/lang/String;)V
    constructor(baseOrSpec: URL | string | null, spec?: string | null, port?: number, file?: string | null) {
        if (port !== undefined) {
            if (typeof baseOrSpec !== 'string' || file == null) {
                throw new NullPointerException();
            }
            const protocol = baseOrSpec.toLowerCase();
            let host = spec ?? null;
            if (host !== null && port < -1) {
                throw new MalformedURLException('Invalid port number :' + port);
            }
            if (!/^(?:http|https|file|ftp|jar|mailto|netdoc)$/.test(protocol)) {
                throw new MalformedURLException('unknown protocol: ' + protocol);
            }
            if (host !== null && /[\x00-\x1f\x7f/\u2047-\u2049\u2100\u2101\u2105\u2106\u2a74\ufe55\ufe56\ufe5f\ufe6b\uff03\uff0f\uff1a\uff1f\uff20]/.test(host)) {
                throw new MalformedURLException('Illegal character found in host: ' + host);
            }
            if (protocol === 'jar' && /^jar:/i.test(file)) {
                throw new MalformedURLException('Nested JAR URLs are not supported');
            }
            if (host?.includes(':') && !host.startsWith('[')) {
                host = '[' + host + ']';
            }
            this.explicitHost = host;
            const authority = host === null ? '' : host + (port === -1 ? '' : ':' + port);
            this.href = protocol + ':' + (authority ? '//' + authority : '') + file;
        } else if (baseOrSpec instanceof URL) {
            try {
                this.href = new globalThis.URL(spec ?? '', baseOrSpec.href).href;
            } catch {
                this.href = `${baseOrSpec.href}${spec ?? ''}`;
            }
        } else {
            this.href = baseOrSpec ?? '';
        }
    }

    // java.net.URL.getProtocol()Ljava/lang/String;
    getProtocol(): string {
        return this.href.split(':', 1)[0].toLowerCase();
    }

    // java.net.URL.openConnection()Ljava/net/URLConnection;
    openConnection(): URLConnection {
        switch (this.getProtocol()) {
            case 'https':
                return new HttpsURLConnection(this);
            case 'http':
                return new HttpURLConnection(this);
            default:
                return new URLConnection(this);
        }
    }

    // java.net.URL.toString()Ljava/lang/String;
    toString(): string {
        return this.href;
    }

    // java.net.URL.getHost()Ljava/lang/String;
    getHost(): string | null {
        if (this.explicitHost !== undefined) {
            return this.explicitHost;
        }
        try {
            return new globalThis.URL(this.href).hostname;
        } catch {
            return 'localhost';
        }
    }

    // java.net.URL.openStream()Ljava/io/InputStream;
    async openStream(): Promise<InputStream> {
        const resp = await fetch(this.href);
        if (!resp.ok) {
            throw new IOException(`HTTP ${resp.status} fetching ${this.href}`);
        }
        const buf = await resp.arrayBuffer();
        return new ByteArrayInputStream(new Int8Array(buf));
    }
}

import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import type { InputStream } from '../io/InputStream';
import { IOException } from '../io/IOException';

// java.net.URL
export class URL {
    readonly href: string;

    // java.net.URL.<init>(Ljava/lang/String;)V
    // java.net.URL.<init>(Ljava/net/URL;Ljava/lang/String;)V
    constructor(baseOrSpec: URL | string | null, spec?: string | null) {
        if (baseOrSpec instanceof URL) {
            try {
                this.href = new globalThis.URL(spec ?? '', baseOrSpec.href).href;
            } catch {
                this.href = `${baseOrSpec.href}${spec ?? ''}`;
            }
        } else {
            this.href = baseOrSpec ?? '';
        }
    }

    // java.net.URL.getHost()Ljava/lang/String;
    getHost(): string {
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

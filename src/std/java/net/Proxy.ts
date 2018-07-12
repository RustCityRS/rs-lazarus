// Copied by rs-lazarus from its std/src/java/net/Proxy.ts into the Old School RuneScape (rev 172)
// client (built 2018-07-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Proxy_Type } from './Proxy_Type';
import type { SocketAddress } from './SocketAddress';

// java.net.Proxy
export class Proxy {
    // java.net.Proxy.NO_PROXY:Ljava/net/Proxy;
    static readonly NO_PROXY: Proxy = new Proxy(Proxy_Type.DIRECT, null);

    private readonly proxyType: Proxy_Type;
    private readonly sa: SocketAddress | null;

    // java.net.Proxy.<init>(Ljava/net/Proxy$Type;Ljava/net/SocketAddress;)V
    constructor(type: Proxy_Type | null, sa: SocketAddress | null) {
        if (type === null) {
            throw new TypeError('NullPointerException');
        }
        if (type !== Proxy_Type.DIRECT && sa === null) {
            throw new TypeError('IllegalArgumentException: type ' + type.name() + ' is not compatible with address null');
        }
        this.proxyType = type;
        this.sa = type === Proxy_Type.DIRECT ? null : sa;
    }

    // java.net.Proxy.type()Ljava/net/Proxy$Type;
    type(): Proxy_Type {
        return this.proxyType;
    }

    // java.net.Proxy.address()Ljava/net/SocketAddress;
    address(): SocketAddress | null {
        return this.sa;
    }

    // java.net.Proxy.toString()Ljava/lang/String;
    toString(): string {
        return this.proxyType === Proxy_Type.DIRECT ? 'DIRECT' : this.proxyType.name() + ' @ ' + String(this.sa);
    }
}

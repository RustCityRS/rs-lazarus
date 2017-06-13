// Copied by rs-lazarus from its std/src/java/net/InetSocketAddress.ts into the Old School RuneScape
// (rev 145) client (built 2017-06-13), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { SocketAddress } from './SocketAddress';

// java.net.InetSocketAddress
export class InetSocketAddress extends SocketAddress {
    private readonly hostname: string;
    private readonly port: number;

    // java.net.InetSocketAddress.<init>(Ljava/lang/String;I)V
    constructor(hostname: string | null, port: number) {
        super();
        if (hostname === null) {
            throw new TypeError('IllegalArgumentException: hostname can\'t be null');
        }
        if (port < 0 || port > 0xffff) {
            throw new RangeError('IllegalArgumentException: port out of range:' + port);
        }
        this.hostname = hostname;
        this.port = port | 0;
    }

    // java.net.InetSocketAddress.getHostName()Ljava/lang/String;
    getHostName(): string {
        return this.hostname;
    }

    // java.net.InetSocketAddress.getPort()I
    getPort(): number {
        return this.port;
    }

    // java.net.InetSocketAddress.toString()Ljava/lang/String;
    override toString(): string {
        return this.hostname + ':' + this.port;
    }
}

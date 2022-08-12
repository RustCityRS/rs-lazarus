// Copied by rs-lazarus from its std/src/java/net/InetAddress.ts into the Old School RuneScape (rev
// 207) client (built 2022-08-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { UnknownHostException } from './UnknownHostException';

// java.net.InetAddress
export class InetAddress {
    private readonly host: string;

    // Holds the hostname or address bytes returned by InetAddress.getByName and getByAddress.
    // Constructs a java.net.InetAddress from its host name and optional address bytes.
    constructor(host: string, private readonly address?: Int8Array) {
        this.host = host;
    }

    // java.net.InetAddress.getByAddress([B)Ljava/net/InetAddress;
    static getByAddress(address: Int8Array | null): InetAddress {
        if (!address || (address.length !== 4 && address.length !== 16)) {
            throw new UnknownHostException();
        }
        const bytes = new Uint8Array(address.buffer, address.byteOffset, address.length);
        const name = bytes.length === 4 ? bytes.join('.') : Array.from({ length: 8 }, (_, i) =>
            ((bytes[i * 2] << 8) | bytes[i * 2 + 1]).toString(16)).join(':');
        return new InetAddress(name, address.slice());
    }

    // java.net.InetAddress.getByName(Ljava/lang/String;)Ljava/net/InetAddress;
    static getByName(host: string | null): InetAddress {
        return new InetAddress(host ?? 'localhost');
    }

    // java.net.InetAddress.getLocalHost()Ljava/net/InetAddress;
    static getLocalHost(): InetAddress {
        return new InetAddress('localhost');
    }

    // java.net.InetAddress.getHostName()Ljava/lang/String;
    getHostName(): string {
        return this.host;
    }

    // java.net.InetAddress.getAddress()[B
    getAddress(): Int8Array {
        if (this.address) {
            return this.address.slice();
        }
        // Pages cannot resolve names, so only literal IPv4 hosts yield a real address.
        const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(this.host);
        if (m !== null && m.slice(1).every((p) => Number(p) <= 255)) {
            return new Int8Array(m.slice(1).map((p) => Number(p)));
        }
        return new Int8Array([127, 0, 0, 1]);
    }
}

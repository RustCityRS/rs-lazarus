// java.net.InetAddress
export class InetAddress {
    private readonly host: string;

    constructor(host: string) {
        this.host = host;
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
        // Pages cannot resolve names, so only literal IPv4 hosts yield a real address.
        const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(this.host);
        if (m !== null && m.slice(1).every((p) => Number(p) <= 255)) {
            return new Int8Array(m.slice(1).map((p) => Number(p)));
        }
        return new Int8Array([127, 0, 0, 1]);
    }
}

// Copied by rs-lazarus from its std/src/java/net/Proxy_Type.ts into the Old School RuneScape (rev
// 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.net.Proxy$Type
export class Proxy_Type {
    // java.net.Proxy$Type.DIRECT:Ljava/net/Proxy$Type;
    static readonly DIRECT: Proxy_Type = new Proxy_Type('DIRECT', 0);
    // java.net.Proxy$Type.HTTP:Ljava/net/Proxy$Type;
    static readonly HTTP: Proxy_Type = new Proxy_Type('HTTP', 1);
    // java.net.Proxy$Type.SOCKS:Ljava/net/Proxy$Type;
    static readonly SOCKS: Proxy_Type = new Proxy_Type('SOCKS', 2);

    private readonly enumName: string;
    private readonly enumOrdinal: number;

    // java.net.Proxy$Type.<init>(Ljava/lang/String;I)V
    private constructor(name: string, ordinal: number) {
        this.enumName = name;
        this.enumOrdinal = ordinal;
    }

    // java.lang.Enum.name()Ljava/lang/String;
    name(): string {
        return this.enumName;
    }

    // java.lang.Enum.ordinal()I
    ordinal(): number {
        return this.enumOrdinal;
    }

    // java.lang.Enum.toString()Ljava/lang/String;
    toString(): string {
        return this.enumName;
    }
}

// Copied by rs-lazarus from its std/src/java/net/ServerSocket.ts into the RuneScape Classic (rev
// 103) client (built 2001-11-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { SocketException } from './SocketException';

// java.net.ServerSocket: a page cannot listen for connections. Early RuneScape Classic stream
// classes keep a server-side constructor that the client itself never calls.
export class ServerSocket {
    // java.net.ServerSocket.<init>(I)V
    constructor(port: number) {
        throw new SocketException(`Cannot listen on port ${port | 0} in a browser`);
    }

    // java.net.ServerSocket.close()V
    close(): void {
    }
}

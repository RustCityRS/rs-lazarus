// Copied by rs-lazarus from its std/src/java/net/SocketException.ts into the RuneScape Classic (rev
// 103) client (built 2001-11-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../io/IOException';

// java.net.SocketException
export class SocketException extends IOException {
    // java.net.SocketException.<init>()V
    // java.net.SocketException.<init>(Ljava/lang/String;)V
    constructor(msg?: string | null) {
        super(msg);
        this.name = 'SocketException';
    }
}

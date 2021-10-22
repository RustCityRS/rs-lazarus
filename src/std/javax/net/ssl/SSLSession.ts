// Copied by rs-lazarus from its std/src/javax/net/ssl/SSLSession.ts into the Old School RuneScape
// (rev 201) client (built 2021-10-22), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { Certificate } from '../../../java/security/cert/Certificate';

// javax.net.ssl.SSLSession
export interface SSLSession {
    // javax.net.ssl.SSLSession.getPeerCertificates()[Ljava/security/cert/Certificate;
    getPeerCertificates(): (Certificate | null)[] | null;
}

import type { Certificate } from '../../../java/security/cert/Certificate';

// javax.net.ssl.SSLSession
export interface SSLSession {
    // javax.net.ssl.SSLSession.getPeerCertificates()[Ljava/security/cert/Certificate;
    getPeerCertificates(): (Certificate | null)[] | null;
}

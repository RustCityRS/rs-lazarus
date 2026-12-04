import { HttpURLConnection } from '../../../java/net/HttpURLConnection';
import type { SSLSocketFactory } from './SSLSocketFactory';
import { IllegalArgumentException } from '../../../java/lang/IllegalArgumentException';

// javax.net.ssl.HttpsURLConnection
export class HttpsURLConnection extends HttpURLConnection {
    private factory: SSLSocketFactory | null = null;

    // javax.net.ssl.HttpsURLConnection.setSSLSocketFactory(Ljavax/net/ssl/SSLSocketFactory;)V
    setSSLSocketFactory(factory: SSLSocketFactory | null): void {
        if (factory === null) {
            throw new IllegalArgumentException('no SSLSocketFactory specified');
        }
        // Fetch negotiates TLS through the browser. Keep the Java object for the matching getter.
        this.factory = factory;
    }

    // javax.net.ssl.HttpsURLConnection.getSSLSocketFactory()Ljavax/net/ssl/SSLSocketFactory;
    getSSLSocketFactory(): SSLSocketFactory | null {
        return this.factory;
    }
}

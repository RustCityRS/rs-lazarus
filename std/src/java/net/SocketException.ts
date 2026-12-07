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

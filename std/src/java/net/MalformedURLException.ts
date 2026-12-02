import { IOException } from '../io/IOException';

// java.net.MalformedURLException
export class MalformedURLException extends IOException {
    // java.net.MalformedURLException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message);
        this.name = 'MalformedURLException';
    }
}

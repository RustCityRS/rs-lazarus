import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';

// java.awt.HeadlessException
export class HeadlessException extends UnsupportedOperationException {
    // java.awt.HeadlessException.<init>()V
    // java.awt.HeadlessException.<init>(Ljava/lang/String;)V
    constructor(msg?: string | null) {
        super(msg);
        this.name = 'HeadlessException';
    }
}

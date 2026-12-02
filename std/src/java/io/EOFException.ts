import { IOException } from './IOException';

// java.io.EOFException
export class EOFException extends IOException {
    // java.io.EOFException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'EOFException';
    }
}

import { IOException } from './IOException';

// java.io.UTFDataFormatException
export class UTFDataFormatException extends IOException {
    // java.io.UTFDataFormatException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'UTFDataFormatException';
    }
}

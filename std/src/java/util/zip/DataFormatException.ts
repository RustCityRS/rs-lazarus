import { Exception } from '../../lang/Exception';

// java.util.zip.DataFormatException
export class DataFormatException extends Exception {
    // java.util.zip.DataFormatException.<init>()V
    // java.util.zip.DataFormatException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'DataFormatException';
    }
}

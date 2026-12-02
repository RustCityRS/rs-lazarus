import { RuntimeException } from './RuntimeException';

// java.lang.ArrayIndexOutOfBoundsException
export class ArrayIndexOutOfBoundsException extends RuntimeException {
    // java.lang.ArrayIndexOutOfBoundsException.<init>(Ljava/lang/String;)V
    // java.lang.ArrayIndexOutOfBoundsException.<init>(I)V
    constructor(message?: string | number | null) {
        super(typeof message === 'number' ? String(message | 0) : message);
    }
}

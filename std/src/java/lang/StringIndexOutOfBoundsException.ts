import { IndexOutOfBoundsException } from './IndexOutOfBoundsException';

// java.lang.StringIndexOutOfBoundsException
export class StringIndexOutOfBoundsException extends IndexOutOfBoundsException {
    // java.lang.StringIndexOutOfBoundsException.<init>()V, (I)V, (Ljava/lang/String;)V
    constructor(detail?: number | string | null) {
        super(typeof detail === 'number' ? 'String index out of range: ' + (detail | 0) : detail);
    }
}

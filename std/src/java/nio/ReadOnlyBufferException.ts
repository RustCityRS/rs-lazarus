import { UnsupportedOperationException } from '../lang/UnsupportedOperationException';

// java.nio.ReadOnlyBufferException
export default class ReadOnlyBufferException extends UnsupportedOperationException {
    // java.nio.ReadOnlyBufferException.<init>()V
    constructor() {
        super();
    }
}

export { ReadOnlyBufferException };

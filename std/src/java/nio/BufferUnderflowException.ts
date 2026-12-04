import { RuntimeException } from '../lang/RuntimeException';

// java.nio.BufferUnderflowException
export default class BufferUnderflowException extends RuntimeException {
    // java.nio.BufferUnderflowException.<init>()V
    constructor() {
        super();
    }
}

export { BufferUnderflowException };

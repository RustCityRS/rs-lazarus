import { LinkageError } from './LinkageError';
import type { Throwable } from './Throwable';

// java.lang.ExceptionInInitializerError
export class ExceptionInInitializerError extends LinkageError {
    // java.lang.ExceptionInInitializerError.exception:Ljava/lang/Throwable;
    private exception: Throwable | null;

    // java.lang.ExceptionInInitializerError.<init>()V
    // java.lang.ExceptionInInitializerError.<init>(Ljava/lang/String;)V
    // java.lang.ExceptionInInitializerError.<init>(Ljava/lang/Throwable;)V
    constructor(detail: string | Throwable | null = null) {
        super(typeof detail === 'string' ? detail : null);
        this.exception = typeof detail === 'string' ? null : detail;
    }

    // java.lang.ExceptionInInitializerError.<init>()V
    // java.lang.ExceptionInInitializerError.<init>(Ljava/lang/String;)V
    // java.lang.ExceptionInInitializerError.<init>(Ljava/lang/Throwable;)V
    override $jdkInit(detail: string | Throwable | null = null): void {
        super.$jdkInit(typeof detail === 'string' ? detail : null);
        this.exception = typeof detail === 'string' ? null : detail;
    }

    // java.lang.ExceptionInInitializerError.getException()Ljava/lang/Throwable;
    getException(): Throwable | null {
        return this.exception;
    }

    // java.lang.ExceptionInInitializerError.getCause()Ljava/lang/Throwable;
    override getCause(): Throwable | null {
        return this.exception;
    }
}

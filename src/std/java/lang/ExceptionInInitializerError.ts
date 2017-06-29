// Copied by rs-lazarus from its std/src/java/lang/ExceptionInInitializerError.ts into the Old
// School RuneScape (rev 147) client (built 2017-06-29), decompiled to TypeScript on 2026-12-09. Do
// not edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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

import { Exception } from '../lang/Exception';
import type { Throwable } from '../lang/Throwable';

// java.io.IOException
export class IOException extends Exception {
    // java.io.IOException.<init>(Ljava/lang/String;)V
    // java.io.IOException.<init>(Ljava/lang/Throwable;)V
    // java.io.IOException.<init>(Ljava/lang/String;Ljava/lang/Throwable;)V
    constructor(message?: string | Throwable | null, cause?: Throwable | null) {
        super(message ?? undefined, cause);
        this.name = 'IOException';
    }
}

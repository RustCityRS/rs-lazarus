import { Exception } from '../lang/Exception';

// java.io.IOException
export class IOException extends Exception {
    // java.io.IOException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message ?? undefined);
        this.name = 'IOException';
    }
}

import { RuntimeException } from '../lang/RuntimeException';

// java.util.MissingResourceException
export class MissingResourceException extends RuntimeException {
    private readonly className: string | null;
    private readonly key: string | null;

    // java.util.MissingResourceException.<init>(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V
    constructor(message: string | null = null, className: string | null = null, key: string | null = null) {
        super(message);
        this.name = 'MissingResourceException';
        this.className = className;
        this.key = key;
    }

    // java.util.MissingResourceException.getClassName()Ljava/lang/String;
    getClassName(): string | null {
        return this.className;
    }

    // java.util.MissingResourceException.getKey()Ljava/lang/String;
    getKey(): string | null {
        return this.key;
    }
}

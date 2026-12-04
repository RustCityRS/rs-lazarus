// java.lang.Throwable
export class Throwable extends globalThis.Error {
    // java.lang.Throwable.cause:Ljava/lang/Throwable;
    private jCause: Throwable | null = null;

    // java.lang.Throwable.<init>(Ljava/lang/String;)V
    // java.lang.Throwable.<init>(Ljava/lang/Throwable;)V
    constructor(message?: string | Throwable | null) {
        super(message?.toString());
        if (message instanceof Throwable) {
            this.jCause = message;
        }
        this.name = new.target.name;
    }

    // java.lang.Throwable.<init>()V
    // java.lang.Throwable.<init>(Ljava/lang/String;)V
    $jdkInit(message?: string | null): void {
        if (message !== undefined && message !== null) {
            this.message = message;
        }
    }

    // java.lang.Throwable.initCause(Ljava/lang/Throwable;)Ljava/lang/Throwable;
    initCause(cause: Throwable | null): this {
        this.jCause = cause;
        return this;
    }

    // java.lang.Throwable.getCause()Ljava/lang/Throwable;
    getCause(): Throwable | null {
        return this.jCause;
    }

    // java.lang.Throwable.getMessage()Ljava/lang/String;
    getMessage(): string | null {
        return this.message || null;
    }

    // java.lang.Throwable.printStackTrace()V
    // java.lang.Throwable.printStackTrace(Ljava/io/PrintStream;)V
    // java.lang.Throwable.printStackTrace(Ljava/io/PrintWriter;)V
    printStackTrace(out?: unknown): void {
        const text = this.stack || (this.message ? `${this.name}: ${this.message}` : this.name);
        if (
            out !== undefined &&
            out !== null &&
            typeof out === 'object' &&
            'println' in out &&
            typeof (out as { println?: unknown }).println === 'function'
        ) {
            (out as { println(s: string): void }).println(text);
            return;
        }
        console.error(this);
    }

    // java.lang.Throwable.toString()Ljava/lang/String;
    override toString(): string {
        return this.message ? `${this.name}: ${this.message}` : this.name;
    }
}

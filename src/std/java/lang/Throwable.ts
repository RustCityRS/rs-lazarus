// Copied by rs-lazarus from its std/src/java/lang/Throwable.ts into the Old School RuneScape (rev
// 214) client (built 2023-06-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.lang.Throwable
export class Throwable extends globalThis.Error {
    // java.lang.Throwable.cause:Ljava/lang/Throwable;
    private jCause: Throwable | null = null;

    // java.lang.Throwable.<init>()V
    // java.lang.Throwable.<init>(Ljava/lang/String;)V
    // java.lang.Throwable.<init>(Ljava/lang/Throwable;)V
    // java.lang.Throwable.<init>(Ljava/lang/String;Ljava/lang/Throwable;)V
    constructor(message?: string | Throwable | null, cause?: Throwable | null) {
        super(message?.toString());
        this.jCause = message instanceof Throwable ? message : cause ?? null;
        this.name = new.target.name;
    }

    // java.lang.Throwable.<init>()V
    // java.lang.Throwable.<init>(Ljava/lang/String;)V
    // java.lang.Throwable.<init>(Ljava/lang/Throwable;)V
    // java.lang.Throwable.<init>(Ljava/lang/String;Ljava/lang/Throwable;)V
    $jdkInit(message?: string | Throwable | null, cause?: Throwable | null): void {
        if (message instanceof Throwable) {
            this.message = message.toString();
            this.jCause = message;
        } else {
            if (message !== null && message !== undefined) {
                this.message = message;
            } else {
                Reflect.deleteProperty(this, 'message');
            }
            this.jCause = cause ?? null;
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
        return Object.hasOwn(this, 'message') ? this.message : null;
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
        const message = this.getMessage();
        return message === null ? this.name : `${this.name}: ${message}`;
    }
}

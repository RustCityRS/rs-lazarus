// java.security.cert.Certificate
export abstract class Certificate {
    // java.security.cert.Certificate.<init>(Ljava/lang/String;)V
    protected constructor(private readonly type: string) {
    }

    // java.security.cert.Certificate.getType()Ljava/lang/String;
    getType(): string {
        return this.type;
    }

    // java.security.cert.Certificate.getEncoded()[B
    abstract getEncoded(): Int8Array;
}

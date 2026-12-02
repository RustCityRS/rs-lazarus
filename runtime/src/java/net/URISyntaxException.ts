import { Exception } from '../lang/Exception';

// java.net.URISyntaxException
export class URISyntaxException extends Exception {
    private readonly input: string;
    private readonly reason: string;

    // java.net.URISyntaxException.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(input: string | null, reason: string | null) {
        super((reason ?? '') + ': ' + (input ?? ''));
        this.input = input ?? '';
        this.reason = reason ?? '';
    }

    // java.net.URISyntaxException.getInput()Ljava/lang/String;
    getInput(): string {
        return this.input;
    }

    // java.net.URISyntaxException.getReason()Ljava/lang/String;
    getReason(): string {
        return this.reason;
    }
}

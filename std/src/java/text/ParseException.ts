import { Exception } from '../lang/Exception';

// java.text.ParseException
export class ParseException extends Exception {
    // java.text.ParseException.<init>(Ljava/lang/String;I)V
    constructor(message: string | null, private readonly offset: number) {
        super(message);
    }

    // java.text.ParseException.getErrorOffset()I
    getErrorOffset(): number {
        return this.offset;
    }
}

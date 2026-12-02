import { Reader } from './Reader';

// java.io.StringReader
export class StringReader extends Reader {
    private readonly lines: string[];
    private idx = 0;

    // java.io.StringReader.<init>(Ljava/lang/String;)V
    constructor(str: string | null) {
        super();
        this.lines = (str ?? '').split(/\r?\n/);
    }

    override readLineInternal(): string | null {
        if (this.idx >= this.lines.length) return null;
        return this.lines[this.idx++];
    }
}

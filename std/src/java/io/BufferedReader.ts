import { Reader } from './Reader';

// java.io.BufferedReader
export class BufferedReader extends Reader {
    // java.io.BufferedReader.in:Ljava/io/Reader;
    private readonly reader: Reader | null;

    // java.io.BufferedReader.<init>(Ljava/io/Reader;)V
    constructor(reader: Reader | null) {
        super();
        this.reader = reader;
    }

    // Reader dispatch for java.io.BufferedReader.readLine()Ljava/lang/String;
    override readLineInternal(): string | null {
        return this.reader ? this.reader.readLineInternal() : null;
    }

    // java.io.BufferedReader.readLine()Ljava/lang/String;
    readLine(): string | null {
        return this.readLineInternal();
    }

    // java.io.BufferedReader.close()V
    override close(): void {
        this.reader?.close();
    }
}

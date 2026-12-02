import { Writer } from './Writer';

// java.io.StringWriter
export class StringWriter extends Writer {
    // java.io.StringWriter.buf:Ljava/lang/StringBuffer;
    private buf = '';

    override writeText(text: string): void {
        this.buf += text;
    }

    // java.io.StringWriter.toString()Ljava/lang/String;
    override toString(): string {
        return this.buf;
    }
}

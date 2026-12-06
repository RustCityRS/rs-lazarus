import { StringBuffer } from '../lang/StringBuffer';
import { Writer } from './Writer';

// java.io.StringWriter
export class StringWriter extends Writer {
    // java.io.StringWriter.buf:Ljava/lang/StringBuffer;
    private readonly buf = new StringBuffer();

    // java.io.StringWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        this.buf.append(text);
    }

    // java.io.StringWriter.getBuffer()Ljava/lang/StringBuffer;
    getBuffer(): StringBuffer {
        return this.buf;
    }

    // java.io.StringWriter.toString()Ljava/lang/String;
    override toString(): string {
        return this.buf.toString();
    }
}

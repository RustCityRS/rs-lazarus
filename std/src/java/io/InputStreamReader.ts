import { ByteArrayInputStream } from './ByteArrayInputStream';
import { FilterInputStream } from './FilterInputStream';
import type { InputStream } from './InputStream';
import { Reader } from './Reader';

// Reader.readLine is synchronous, so the bytes must already be in memory: unwrap filter streams
// down to a ByteArrayInputStream (what URL.openStream returns) and take everything it holds.
function drainSync(stream: InputStream | null): Uint8Array | null {
    if (stream instanceof ByteArrayInputStream) return stream.readAllRemainingSync();
    if (stream instanceof FilterInputStream) return drainSync(stream.$inner());
    return null;
}

// java.io.InputStreamReader
export class InputStreamReader extends Reader {
    private readonly input: InputStream | null;
    private lines: string[] | null = null;
    private idx = 0;

    // java.io.InputStreamReader.<init>(Ljava/io/InputStream;)V
    constructor(input: InputStream | null) {
        super();
        this.input = input;
    }

    // Supplies decoded lines to java.io.BufferedReader.readLine()Ljava/lang/String;
    override readLineInternal(): string | null {
        if (this.lines === null) {
            const bytes = drainSync(this.input);
            let text = '';
            if (bytes !== null) {
                // Platform default charset (windows-1252 on the original clients); latin-1 is the
                // byte-preserving equivalent for the ASCII/latin text the client reads this way.
                for (let i = 0; i < bytes.length; i++) text += String.fromCharCode(bytes[i]);
            }
            this.lines = text.length === 0 ? [] : text.split(/\r\n|\r|\n/);
            if (this.lines.length > 0 && this.lines[this.lines.length - 1] === '') this.lines.pop();
        }
        if (this.idx >= this.lines.length) return null;
        return this.lines[this.idx++];
    }

    // java.io.InputStreamReader.close()V
    override close(): void {
        this.input?.close();
    }
}

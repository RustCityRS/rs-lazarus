import { IOException } from './IOException';
import { OutputStream } from './OutputStream';

// java.io.ObjectOutputStream
// Java serialization is not supported (as in ObjectInputStream): writeObject throws IOException,
// which callers that save to a file already handle.
export class ObjectOutputStream extends OutputStream {
    private readonly out: OutputStream | null;

    // java.io.ObjectOutputStream.<init>(Ljava/io/OutputStream;)V
    constructor(out: OutputStream | null) {
        super();
        this.out = out;
    }

    // java.io.ObjectOutputStream.writeObject(Ljava/lang/Object;)V
    writeObject(_obj: unknown): void {
        throw new IOException('Object serialization unsupported');
    }

    // java.io.ObjectOutputStream.close()V
    override close(): void {
        this.out?.close();
    }
}

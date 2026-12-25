import { InputStream } from './InputStream';
import { StreamCorruptedException } from './StreamCorruptedException';

// java.io.ObjectInputStream
export class ObjectInputStream extends InputStream {
    // java.io.ObjectInputStream.<init>(Ljava/io/InputStream;)V
    constructor(private readonly input: InputStream | null) {
        super();
    }

    // java.io.ObjectInputStream.readObject()Ljava/lang/Object;
    readObject(): unknown {
        if (this.input === null) {
            throw new StreamCorruptedException('Null input stream');
        }
        throw new StreamCorruptedException('Object deserialization unsupported');
    }
}

import { IOException } from './IOException';

// java.io.FileNotFoundException
export class FileNotFoundException extends IOException {
    // java.io.FileNotFoundException.<init>(Ljava/lang/String;)V
    constructor(message?: string | null) {
        super(message);
        this.name = 'FileNotFoundException';
    }
}

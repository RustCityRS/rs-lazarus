import type { InputStream } from '../io/InputStream';

// java.lang.Process
export abstract class Process {
    // java.lang.Process.getInputStream()Ljava/io/InputStream;
    abstract getInputStream(): InputStream;
}

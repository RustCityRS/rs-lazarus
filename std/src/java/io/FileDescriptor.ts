// java.io.FileDescriptor
export class FileDescriptor {
    // Binds the descriptor to its backing file when opened by java.io.RandomAccessFile.
    constructor(private readonly flush: () => void | Promise<void>) {
    }

    // java.io.FileDescriptor.sync()V
    async sync(): Promise<void> {
        await this.flush();
    }
}

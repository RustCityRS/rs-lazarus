import { SocketException } from './SocketException';

// java.net.ServerSocket: a page cannot listen for connections. Early RuneScape Classic stream
// classes keep a server-side constructor that the client itself never calls.
export class ServerSocket {
    // java.net.ServerSocket.<init>(I)V
    constructor(port: number) {
        throw new SocketException(`Cannot listen on port ${port | 0} in a browser`);
    }

    // java.net.ServerSocket.close()V
    close(): void {
    }
}

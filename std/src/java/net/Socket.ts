import { InputStream } from '../io/InputStream';
import { IOException } from '../io/IOException';
import { OutputStream } from '../io/OutputStream';
import { InetAddress } from './InetAddress';
import { Proxy } from './Proxy';
import type { SocketAddress } from './SocketAddress';

// Browser implementation of the java.io.InputStream returned by java.net.Socket.getInputStream().
class WebSocketInputStream extends InputStream {
    private readonly chunks: Uint8Array[] = [];
    private headOffset = 0;
    private buffered = 0;
    private closed = false;
    private waiters: Array<() => void> = [];

    pushBytes(bytes: Uint8Array): void {
        if (bytes.length === 0) return;
        this.chunks.push(bytes);
        this.buffered += bytes.length;
        this.wakeWaiters();
    }

    markClosed(): void {
        this.closed = true;
        this.wakeWaiters();
    }

    private wakeWaiters(): void {
        while (this.waiters.length > 0) {
            this.waiters.shift()?.();
        }
    }

    private async waitForData(): Promise<void> {
        if (this.buffered > 0 || this.closed) return;
        await new Promise<void>((resolve) => {
            this.waiters.push(resolve);
        });
    }

    // java.io.InputStream.available()I
    override available(): number {
        return this.buffered | 0;
    }

    // java.io.InputStream.read()I
    override read(): Promise<number>;
    // java.io.InputStream.read([BII)I
    override read(b: Int8Array | null, off: number, len: number): Promise<number>;
    // java.io.InputStream.read()I
    // java.io.InputStream.read([B)I
    // java.io.InputStream.read([BII)I
    override async read(b?: Int8Array | null, off = 0, len = 0): Promise<number> {
        while (this.buffered === 0) {
            if (this.closed) return -1;
            await this.waitForData();
        }
        if (b === undefined) {
            const head = this.chunks[0];
            const val = head[this.headOffset++] & 0xff;
            this.buffered--;
            if (this.headOffset >= head.length) {
                this.chunks.shift();
                this.headOffset = 0;
            }
            return val;
        }
        if (b === null) throw new TypeError('NullPointerException');
        if (len <= 0) return 0;
        let written = 0;
        const max = Math.min(len | 0, this.buffered);
        while (written < max && this.chunks.length > 0) {
            const head = this.chunks[0];
            const take = Math.min(max - written, head.length - this.headOffset);
            for (let i = 0; i < take; i++) {
                b[(off | 0) + written + i] = head[this.headOffset + i];
            }
            this.headOffset += take;
            this.buffered -= take;
            written += take;
            if (this.headOffset >= head.length) {
                this.chunks.shift();
                this.headOffset = 0;
            }
        }
        return written;
    }

    // java.io.InputStream.close()V
    override close(): void {
        this.markClosed();
    }
}

// Browser implementation of the java.io.OutputStream returned by java.net.Socket.getOutputStream().
class WebSocketOutputStream extends OutputStream {
    constructor(private readonly ws: WebSocket) {
        super();
    }

    // java.io.OutputStream.write(I)V
    // java.io.OutputStream.write([B)V
    // java.io.OutputStream.write([BII)V
    override write(b: Int8Array | number | null, off = 0, len?: number): void {
        if (this.ws.readyState !== WebSocket.OPEN) {
            throw new IOException('Socket closed');
        }
        if (typeof b === 'number') {
            this.ws.send(new Uint8Array([b & 0xff]));
        } else if (b instanceof Int8Array) {
            const start = off | 0;
            const count = (len ?? b.length - start) | 0;
            if (count <= 0) return;
            const payload = new Uint8Array(count);
            for (let i = 0; i < count; i++) payload[i] = b[start + i] & 0xff;
            this.ws.send(payload);
        }
    }

    // java.io.OutputStream.close()V
    override close(): void {
        if (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING) {
            this.ws.close();
        }
    }
}

export type SocketUrlResolver = (host: string, port: number) => string;

// java.net.Socket
export class Socket {
    /** Customizable WebSocket URL resolver (defaults to current page origin ws:// or wss://). */
    static urlResolver: SocketUrlResolver = (host, _port) => {
        if (typeof location !== 'undefined' && location.host) {
            const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
            return `${proto}//${location.host}/`;
        }
        return `ws://${host}:8080/`;
    };

    private readonly ws: WebSocket;
    private readonly input: WebSocketInputStream;
    private readonly output: WebSocketOutputStream;

    // Constructs the java.net.Socket wrapper around an established WebSocket connection.
    constructor(ws: WebSocket, input: WebSocketInputStream) {
        this.ws = ws;
        this.input = input;
        this.output = new WebSocketOutputStream(ws);
    }

    // java.net.Socket.<init>(Ljava/net/InetAddress;I)V
    // java.net.Socket.<init>(Ljava/lang/String;I)V
    // java.net.Socket.<init>(Ljava/net/Proxy;)V
    static async open(address: InetAddress | string | Proxy | null, port = 0): Promise<Socket> {
        if (address instanceof Proxy) {
            // An unconnected socket would need a synchronous connect(); every socket here is a
            // WebSocket opened in one step, so proxied sockets are refused like a failed connect.
            throw new IOException(`Proxied sockets are not supported (${address.toString()})`);
        }
        const host =
            address instanceof InetAddress
                ? address.getHostName()
                : typeof address === 'string'
                  ? address
                  : 'localhost';
        const url = Socket.urlResolver(host, port | 0);
        const ws = new WebSocket(url, 'binary');
        ws.binaryType = 'arraybuffer';
        const input = new WebSocketInputStream();

        ws.onmessage = (ev: MessageEvent) => {
            if (ev.data instanceof ArrayBuffer) {
                input.pushBytes(new Uint8Array(ev.data));
            }
        };
        ws.onclose = () => input.markClosed();

        await new Promise<void>((resolve, reject) => {
            ws.onopen = () => resolve();
            ws.onerror = () => {
                input.markClosed();
                reject(new IOException(`WebSocket connection failed: ${url}`));
            };
        });

        return new Socket(ws, input);
    }

    // java.net.Socket.getInputStream()Ljava/io/InputStream;
    getInputStream(): InputStream {
        return this.input;
    }

    // java.net.Socket.getOutputStream()Ljava/io/OutputStream;
    getOutputStream(): OutputStream {
        return this.output;
    }

    // java.net.Socket.connect(Ljava/net/SocketAddress;)V
    connect(_endpoint: SocketAddress | null): void {
        // Sockets are connected when opened, as with a JVM socket that is already connected.
        throw new IOException('Socket is already connected');
    }

    // java.net.Socket.setSoTimeout(I)V
    setSoTimeout(_timeout: number): void {}

    // java.net.Socket.setTcpNoDelay(Z)V
    setTcpNoDelay(_on: boolean): void {}

    // java.net.Socket.close()V
    close(): void {
        this.input.close();
        this.output.close();
        if (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING) {
            this.ws.close();
        }
    }
}

// Copied by rs-lazarus from its std/src/java/net/HttpURLConnection.ts into the Old School RuneScape
// (rev 200) client (built 2021-09-22), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { URLConnection } from './URLConnection';
import { ProtocolException } from './ProtocolException';
import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import { ByteArrayOutputStream } from '../io/ByteArrayOutputStream';
import { IOException } from '../io/IOException';
import { HashMap } from '../util/HashMap';
import { ArrayList } from '../util/ArrayList';

// java.net.HttpURLConnection
export class HttpURLConnection extends URLConnection {
    private method = 'GET';
    private followRedirects = true;
    private body?: ByteArrayOutputStream;
    private response?: Response;
    private loading?: Promise<void>;
    private stream: ByteArrayInputStream | null = null;
    private controller?: AbortController;

    // java.net.HttpURLConnection.getContentLength()I
    override async getContentLength(): Promise<number> {
        await this.connect();
        const header = this.response!.headers.get('content-length');
        const size = header === null ? -1 : Number(header);
        return Number.isInteger(size) && size >= 0 && size <= 2147483647 ? size : -1;
    }

    // java.net.HttpURLConnection.setRequestMethod(Ljava/lang/String;)V
    setRequestMethod(method: string | null): void {
        if (this.connected || !method || !['GET', 'POST', 'HEAD', 'OPTIONS', 'PUT', 'DELETE', 'TRACE'].includes(method)) {
            throw new ProtocolException('Invalid request method: ' + method);
        }
        this.method = method;
    }

    // java.net.HttpURLConnection.setInstanceFollowRedirects(Z)V
    setInstanceFollowRedirects(follow: boolean): void {
        this.followRedirects = follow;
    }

    // java.net.HttpURLConnection.getOutputStream()Ljava/io/OutputStream;
    override getOutputStream(): ByteArrayOutputStream {
        if (!this.outputEnabled || this.loading) {
            throw new ProtocolException('Connection is not open for writing');
        }
        if (this.method === 'GET') {
            this.method = 'POST';
        }
        this.connected = true;
        return this.body ??= new ByteArrayOutputStream();
    }

    // java.net.HttpURLConnection.connect()V
    override connect(): Promise<void> {
        if (!this.loading) {
            this.connected = true;
            this.controller = new AbortController();
            this.loading = this.readResponse(this.controller);
        }
        return this.loading;
    }

    // java.net.HttpURLConnection.disconnect()V
    disconnect(): void {
        this.controller?.abort();
        this.loading = undefined;
        this.response = undefined;
        this.stream = null;
        this.body = undefined;
        this.connected = false;
    }

    // java.net.HttpURLConnection.getResponseCode()I
    async getResponseCode(): Promise<number> {
        await this.connect();
        return this.response!.status;
    }

    // java.net.HttpURLConnection.getResponseMessage()Ljava/lang/String;
    async getResponseMessage(): Promise<string | null> {
        await this.connect();
        return this.response!.statusText || null;
    }

    // java.net.HttpURLConnection.getInputStream()Ljava/io/InputStream;
    override async getInputStream(): Promise<ByteArrayInputStream> {
        if (!this.inputEnabled) {
            throw new ProtocolException('Connection is not open for reading');
        }
        const status = await this.getResponseCode();
        if (status >= 400) {
            throw new IOException('Server returned HTTP response code: ' + status);
        }
        return this.stream!;
    }

    // java.net.HttpURLConnection.getErrorStream()Ljava/io/InputStream;
    getErrorStream(): ByteArrayInputStream | null {
        return this.response && this.response.status >= 400 ? this.stream : null;
    }

    // java.net.HttpURLConnection.getHeaderFields()Ljava/util/Map;
    async getHeaderFields(): Promise<HashMap<string, ArrayList<string>>> {
        await this.connect();
        const fields = new HashMap<string, ArrayList<string>>();
        const add = (key: string | null, value: string) => {
            const list = fields.get(key) ?? new ArrayList<string>();
            list.add(value);
            fields.put(key, list);
        };
        const response = this.response!;
        add(null, 'HTTP/1.1 ' + response.status + ' ' + response.statusText);
        response.headers.forEach((value, key) => add(key, value));
        return fields;
    }

    // Performs the browser fetch backing java.net.HttpURLConnection.connect()V.
    private async readResponse(controller: AbortController): Promise<void> {
        let timer = this.timeout ? setTimeout(() => controller.abort(), this.timeout) : undefined;
        try {
            const body = this.body?.toByteArray();
            const response = await fetch(this.url.href, {
                method: this.method, headers: this.headers, redirect: this.followRedirects ? 'follow' : 'manual',
                cache: this.useCaches ? 'default' : 'no-store', signal: controller.signal,
                body: body && new Uint8Array(body),
            });
            clearTimeout(timer);
            timer = this.readTimeout ? setTimeout(() => controller.abort(), this.readTimeout) : undefined;
            const bytes = new Int8Array(await response.arrayBuffer());
            if (controller.signal.aborted || response.type === 'opaqueredirect') {
                throw new IOException('Response is unavailable');
            }
            this.response = response;
            this.stream = new ByteArrayInputStream(bytes);
        } catch (cause) {
            throw cause instanceof IOException ? cause : new IOException(String(cause));
        } finally {
            clearTimeout(timer);
        }
    }
}

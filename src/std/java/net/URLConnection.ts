// Copied by rs-lazarus from its std/src/java/net/URLConnection.ts into the Old School RuneScape
// (rev 122) client (built 2016-09-21), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { OutputStream } from '../io/OutputStream';
import type { URL } from './URL';
import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import { IOException } from '../io/IOException';
import { IllegalStateException } from '../lang/IllegalStateException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.net.URLConnection
export class URLConnection {
    protected inputEnabled = true;
    protected connected = false;
    protected outputEnabled = false;
    protected timeout = 0;
    protected readTimeout = 0;
    protected readonly headers = new Headers();
    protected useCaches = true;

    // java.net.URLConnection.<init>(Ljava/net/URL;)V
    constructor(protected readonly url: URL) {
    }

    // java.net.URLConnection.setDoInput(Z)V
    setDoInput(enabled: boolean): void {
        this.checkMutable();
        this.inputEnabled = enabled;
    }

    // java.net.URLConnection.getContentLength()I
    async getContentLength(): Promise<number> {
        await this.connect();
        return -1;
    }

    // java.net.URLConnection.getOutputStream()Ljava/io/OutputStream;
    getOutputStream(): OutputStream {
        throw new IOException('Protocol does not support output');
    }

    // java.net.URLConnection.setConnectTimeout(I)V
    setConnectTimeout(ms: number): void {
        if (ms < 0) {
            throw new IllegalArgumentException('timeout is negative');
        }
        this.timeout = ms;
    }

    // java.net.URLConnection.setReadTimeout(I)V
    setReadTimeout(ms: number): void {
        if (ms < 0) {
            throw new IllegalArgumentException('timeout is negative');
        }
        this.readTimeout = ms;
    }

    // java.net.URLConnection.setUseCaches(Z)V
    setUseCaches(value: boolean): void {
        this.checkMutable();
        this.useCaches = value;
    }

    // java.net.URLConnection.setDoOutput(Z)V
    setDoOutput(enabled: boolean): void {
        this.checkMutable();
        this.outputEnabled = enabled;
    }

    // java.net.URLConnection.setRequestProperty(Ljava/lang/String;Ljava/lang/String;)V
    setRequestProperty(key: string | null, value: string | null): void {
        this.checkMutable();
        if (key === null) {
            throw new NullPointerException();
        }
        this.headers.set(key, value ?? '');
    }

    // java.net.URLConnection.connect()V
    async connect(): Promise<void> {
        await this.getInputStream();
    }

    // java.net.URLConnection.getInputStream()Ljava/io/InputStream;
    async getInputStream(): Promise<ByteArrayInputStream> {
        this.connected = true;
        const response = await fetch(this.url.href, { headers: this.headers });
        if (!response.ok) {
            throw new IOException('HTTP ' + response.status);
        }
        return new ByteArrayInputStream(new Int8Array(await response.arrayBuffer()));
    }

    // Enforces the pre-connect setter contract of java.net.URLConnection.
    protected checkMutable(): void {
        if (this.connected) {
            throw new IllegalStateException('Already connected');
        }
    }
}

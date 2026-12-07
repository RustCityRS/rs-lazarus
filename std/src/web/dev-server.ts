// Local Bun dev server that serves the decompiled client (`client.html`, `dist/client.js`,
// and compiled WASM kernels at `/wasm/*`) and transparently proxies RS2 cache HTTP
// requests, SoundFonts, and WebSocket game traffic to rs-majula.

import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';

const clientDir = resolve(process.argv[2] ?? process.cwd());
const runtimeWasmDir = join(clientDir, 'wasm');
const port = Number(process.env.PORT ?? 3000);
const upstreamHttp = (process.env.UPSTREAM ?? 'http://127.0.0.1:8080').replace(/\/$/, '');
const upstreamWsBase = upstreamHttp.replace(/^http/i, 'ws');
const upstreamHost = new URL(upstreamHttp).host;

interface WsProxyData {
    path: string;
    upstream: WebSocket | null;
    pending: Array<string | ArrayBuffer | Uint8Array>;
}

const server = Bun.serve<WsProxyData>({
    port,
    async fetch(req, srv) {
        const url = new URL(req.url);
        const upgrade = req.headers.get('upgrade');
        if (upgrade && upgrade.toLowerCase() === 'websocket') {
            const ok = srv.upgrade(req, {
                data: { path: `${url.pathname}${url.search}`, upstream: null, pending: [] },
            });
            if (ok) return undefined;
            return new Response('WebSocket upgrade failed', { status: 400 });
        }

        if (url.pathname === '/' || url.pathname === '/client.html') {
            return new Response(Bun.file(join(clientDir, 'client.html')), {
                headers: {
                    'content-type': 'text/html; charset=utf-8',
                    'cache-control': 'no-store',
                    'cross-origin-opener-policy': 'same-origin',
                    'cross-origin-embedder-policy': 'require-corp',
                },
            });
        }

        // the client's parameters (next to the page): the example the decompiler put in dist/,
        // or else the upstream server's
        if (url.pathname === '/jav_config.ws' && existsSync(join(clientDir, 'dist', 'jav_config.ws'))) {
            return new Response(Bun.file(join(clientDir, 'dist', 'jav_config.ws')), {
                headers: { 'content-type': 'text/plain; charset=ISO-8859-1', 'cache-control': 'no-store' },
            });
        }

        // Static splash image or other root asset copied beside dist/jav_config.ws
        if (/^\/[^/]+\.(gif|png|jpe?g|webp|ico)$/i.test(url.pathname) && !url.pathname.includes('..')) {
            const fileName = url.pathname.slice(1);
            const assetPath = existsSync(join(clientDir, 'dist', fileName))
                ? join(clientDir, 'dist', fileName)
                : join(clientDir, fileName);
            if (existsSync(assetPath)) {
                return new Response(Bun.file(assetPath), {
                    headers: { 'cache-control': 'no-store' },
                });
            }
        }

        if (url.pathname.startsWith('/dist/')) {
            const localPath = join(clientDir, url.pathname.slice(1));
            if (existsSync(localPath)) {
                return new Response(Bun.file(localPath), {
                    headers: { 'cache-control': 'no-store' },
                });
            }
        }

        if (url.pathname.startsWith('/wasm/')) {
            const fileName = url.pathname.slice('/wasm/'.length).replace(/[^a-zA-Z0-9._-]/g, '');
            const wasmPath = join(runtimeWasmDir, fileName);
            if (existsSync(wasmPath)) {
                const ct = fileName.endsWith('.wasm')
                    ? 'application/wasm'
                    : 'application/octet-stream';
                return new Response(Bun.file(wasmPath), {
                    headers: { 'content-type': ct },
                });
            }
        }

        if (url.pathname.startsWith('/resource/') && !url.pathname.includes('..')) {
            const rel = decodeURIComponent(url.pathname.slice('/resource/'.length));
            if (rel && !rel.includes('..') && !rel.includes('\\') && !rel.includes(':')) {
                const resourcePath = join(clientDir, 'resource', rel);
                if (existsSync(resourcePath)) {
                    return new Response(Bun.file(resourcePath), {
                        headers: { 'cache-control': 'no-store' },
                    });
                }
            }
        }

        if (url.pathname === '/favicon.ico') {
            return new Response(null, { status: 204 });
        }

        // Proxy RS2 cache archives (`crc`, `title`, `config`, `media`, `models`, soundfont, etc.)
        const targetUrl = `${upstreamHttp}${url.pathname}${url.search}`;
        try {
            const resp = await fetch(targetUrl, {
                method: req.method,
                headers: { host: upstreamHost },
            });
            const body = await resp.arrayBuffer();
            const headers = new Headers();
            const ct = resp.headers.get('content-type');
            if (ct) headers.set('content-type', ct);
            return new Response(body, { status: resp.status, headers });
        } catch (err) {
            return new Response(`Upstream proxy error (${targetUrl}): ${String(err)}`, {
                status: 502,
            });
        }
    },
    websocket: {
        open(ws) {
            const up = new WebSocket(`${upstreamWsBase}${ws.data.path || '/'}`, 'binary');
            up.binaryType = 'arraybuffer';
            ws.data.upstream = up;
            up.onopen = () => {
                for (const msg of ws.data.pending) {
                    up.send(msg);
                }
                ws.data.pending.length = 0;
            };
            up.onmessage = (ev) => {
                if (ev.data instanceof ArrayBuffer) {
                    ws.sendBinary(new Uint8Array(ev.data));
                } else if (typeof ev.data === 'string') {
                    ws.sendText(ev.data);
                }
            };
            up.onclose = () => ws.close();
            up.onerror = () => ws.close();
        },
        message(ws, message) {
            const up = ws.data.upstream;
            const payload =
                typeof message === 'string'
                    ? message
                    : new Uint8Array(message.buffer, message.byteOffset, message.byteLength);
            if (up && up.readyState === WebSocket.OPEN) {
                up.send(payload);
            } else {
                ws.data.pending.push(payload);
            }
        },
        close(ws) {
            ws.data.upstream?.close();
            ws.data.upstream = null;
        },
    },
});

console.log(`[lazarus-dev] Serving ${clientDir} at http://localhost:${server.port}/`);
console.log(`[lazarus-dev] Serving WASM drop-ins from ${runtimeWasmDir} at /wasm/*`);
console.log(`[lazarus-dev] Proxying RS2 cache & WebSocket traffic -> ${upstreamHttp}`);

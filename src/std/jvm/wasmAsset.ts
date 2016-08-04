// Copied by rs-lazarus from its std/src/jvm/wasmAsset.ts into the Old School RuneScape (rev 120)
// client (built 2016-08-04), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The WASM files a client loads (its natives, the JS5 decompressors, the MIDI synth), by URL. The
// bundler bakes the client's wasm/ folder into client.js (LAZARUS_WASM: file name to the file
// deflated, in base64), so a server needs only the page and client.js; a file not baked in is fetched.

declare const LAZARUS_WASM: Readonly<Record<string, string>> | undefined;

const baked: Readonly<Record<string, string>> = typeof LAZARUS_WASM === 'undefined' ? {} : LAZARUS_WASM;

const fromBase64 = (Uint8Array as unknown as { fromBase64?: (text: string) => Uint8Array<ArrayBuffer> }).fromBase64;

function decodeBase64(text: string): Uint8Array<ArrayBuffer> {
    if (fromBase64 !== undefined) return fromBase64(text);
    const binary = atob(text);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
}

/** The bytes of `url` (e.g. `/wasm/sw3d.wasm`): baked into client.js, else fetched; null if neither. */
export async function wasmBytes(url: string): Promise<ArrayBuffer | null> {
    const deflated = baked[url.slice(url.lastIndexOf('/') + 1)];
    if (deflated !== undefined) {
        const stream = new Blob([decodeBase64(deflated)]).stream().pipeThrough(new DecompressionStream('deflate-raw'));
        return await new Response(stream).arrayBuffer();
    }
    if (typeof fetch === 'undefined') return null;
    const resp = await fetch(url, { credentials: 'same-origin' });
    return resp.ok ? await resp.arrayBuffer() : null;
}

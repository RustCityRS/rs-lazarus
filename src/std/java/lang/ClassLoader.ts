// Copied by rs-lazarus from its std/src/java/lang/ClassLoader.ts into the Old School RuneScape (rev
// 170) client (built 2018-05-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Class } from './Class';
import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import { ClassNotFoundException } from './ClassNotFoundException';
import { NullPointerException } from './NullPointerException';

declare const LAZARUS_RESOURCES: Readonly<Record<string, string>> | undefined;

const bakedResources: Readonly<Record<string, string>> | undefined =
    typeof LAZARUS_RESOURCES === 'undefined' ? undefined : LAZARUS_RESOURCES;

const fromBase64 = (
    Uint8Array as unknown as { fromBase64?: (text: string) => Uint8Array<ArrayBuffer> }
).fromBase64;

function decodeBase64ToInt8(text: string): Int8Array {
    if (fromBase64 !== undefined) {
        const u8 = fromBase64(text);
        return new Int8Array(u8.buffer, u8.byteOffset, u8.byteLength);
    }
    const binary = atob(text);
    const out = new Int8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
        out[i] = binary.charCodeAt(i);
    }
    return out;
}

function readLocalResource(name: string): Int8Array | undefined {
    if (!import.meta.url.startsWith('file:')) return undefined;
    const segments = name.split('/');
    if (
        segments.length === 0 ||
        segments.some((s) => !s || s === '.' || s === '..' || s.includes('\\') || s.includes(':'))
    ) {
        return undefined;
    }
    const nodeFs = (
        globalThis as {
            process?: {
                getBuiltinModule?: (id: string) => { readFileSync: (url: URL) => Uint8Array };
            };
        }
    ).process?.getBuiltinModule?.('node:fs');
    if (!nodeFs) return undefined;
    try {
        const bytes = nodeFs.readFileSync(
            new URL(`../../../../resource/${segments.join('/')}`, import.meta.url),
        );
        const copy = new Int8Array(bytes.byteLength);
        copy.set(bytes);
        return copy;
    } catch {
        return undefined;
    }
}

type ClassLookup = (name: string | null) => Class;
let lookupClass: ClassLookup | null = null;

export function registerClassLookup(fn: ClassLookup): void {
    lookupClass = fn;
}

// java.lang.ClassLoader
export class ClassLoader {
    private static readonly resources = new Map<string, Int8Array>();

    // Installs a non-class JAR entry for getResourceAsStream.
    static registerResource(name: string, bytes: Int8Array): void {
        ClassLoader.resources.set(name, bytes);
    }

    // Preloads raw `resource/` files over HTTP when running unbundled from `src/` in a browser;
    // in `dist/client.js` (`LAZARUS_RESOURCES` defined) or local `file:` execution this is a no-op.
    static async loadResources(names: readonly string[]): Promise<void> {
        if (bakedResources !== undefined || typeof fetch === 'undefined' || import.meta.url.startsWith('file:')) {
            return;
        }
        await Promise.all(
            names.map(async (name) => {
                if (ClassLoader.resources.has(name)) return;
                const resp = await fetch(`/resource/${encodeURI(name)}`, { credentials: 'same-origin' });
                if (resp.ok) {
                    ClassLoader.resources.set(name, new Int8Array(await resp.arrayBuffer()));
                }
            }),
        );
    }

    // java.lang.ClassLoader.getResourceAsStream(Ljava/lang/String;)Ljava/io/InputStream;
    getResourceAsStream(name: string | null): ByteArrayInputStream | null {
        // Class creates a ClassLoader at startup, so this module keeps the null check local.
        if (name === null || name === undefined) {
            throw new NullPointerException();
        }
        let data = ClassLoader.resources.get(name);
        if (data === undefined) {
            const b64 = bakedResources?.[name];
            if (b64 !== undefined) {
                data = decodeBase64ToInt8(b64);
                ClassLoader.resources.set(name, data);
            } else if (bakedResources === undefined) {
                data = readLocalResource(name);
                if (data !== undefined) {
                    ClassLoader.resources.set(name, data);
                }
            }
        }
        return data === undefined ? null : new ByteArrayInputStream(data);
    }

    // java.lang.ClassLoader.loadClass(Ljava/lang/String;)Ljava/lang/Class;
    loadClass(name: string | null): Class {
        if (!lookupClass) {
            throw new Error('ClassLoader not initialized');
        }
        if (name?.startsWith('[')) {
            throw new ClassNotFoundException(name);
        }
        return lookupClass(name);
    }
}

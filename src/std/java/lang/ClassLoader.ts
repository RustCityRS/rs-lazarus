// Copied by rs-lazarus from its std/src/java/lang/ClassLoader.ts into the RuneScape 245.2 client
// (built 2004-07-13), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Class } from './Class';
import { ByteArrayInputStream } from '../io/ByteArrayInputStream';
import { ClassNotFoundException } from './ClassNotFoundException';
import { NullPointerException } from './NullPointerException';

type ClassLookup = (name: string | null) => Class;
let lookupClass: ClassLookup | null = null;

export function registerClassLookup(fn: ClassLookup): void {
    lookupClass = fn;
}

// java.lang.ClassLoader
export class ClassLoader {
    private static readonly resources = new Map<string, Int8Array>();

    // Installs a non-class JAR entry for getResourceAsStream when the generated program loads.
    static registerResource(name: string, bytes: Int8Array): void {
        ClassLoader.resources.set(name, bytes);
    }

    // java.lang.ClassLoader.getResourceAsStream(Ljava/lang/String;)Ljava/io/InputStream;
    getResourceAsStream(name: string | null): ByteArrayInputStream | null {
        // Class creates a ClassLoader at startup, so this module keeps the null check local.
        if (name === null || name === undefined) {
            throw new NullPointerException();
        }
        const data = ClassLoader.resources.get(name);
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

// Copied by rs-lazarus from its std/src/java/util/ResourceBundle.ts into the Old School RuneScape
// (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { ClassLoader } from '../lang/ClassLoader';
import { NullPointerException } from '../lang/NullPointerException';
import type { Enumeration } from './Enumeration';
import type { Locale } from './Locale';
import { MissingResourceException } from './MissingResourceException';
import { NoSuchElementException } from './NoSuchElementException';

// java.util.ResourceBundle
export abstract class ResourceBundle {
    private readonly entries: Map<string, unknown>;

    protected constructor(entries: Map<string, unknown> = new Map()) {
        this.entries = entries;
    }

    // java.util.ResourceBundle.getBundle(Ljava/lang/String;)Ljava/util/ResourceBundle;
    // java.util.ResourceBundle.getBundle(Ljava/lang/String;Ljava/util/Locale;)Ljava/util/ResourceBundle;
    // java.util.ResourceBundle.getBundle(Ljava/lang/String;Ljava/util/Locale;Ljava/lang/ClassLoader;)Ljava/util/ResourceBundle;
    static getBundle(baseName: string | null, _locale?: Locale | null, _loader?: ClassLoader | null): ResourceBundle {
        if (baseName === null) {
            throw new NullPointerException();
        }
        throw new MissingResourceException(`Can't find bundle for base name ${baseName}`, baseName, '');
    }

    // java.util.ResourceBundle.getKeys()Ljava/util/Enumeration;
    getKeys(): Enumeration<string> {
        const keys = [...this.entries.keys()];
        let index = 0;
        return {
            hasMoreElements(): boolean {
                return index < keys.length;
            },
            nextElement(): string {
                if (index >= keys.length) {
                    throw new NoSuchElementException();
                }
                return keys[index++];
            },
        };
    }

    // java.util.ResourceBundle.containsKey(Ljava/lang/String;)Z
    containsKey(key: string | null): boolean {
        if (key === null) {
            throw new NullPointerException();
        }
        return this.entries.has(key);
    }

    // java.util.ResourceBundle.getObject(Ljava/lang/String;)Ljava/lang/Object;
    getObject(key: string | null): unknown {
        if (key === null) {
            throw new NullPointerException();
        }
        if (!this.entries.has(key)) {
            throw new MissingResourceException(`Can't find resource for key ${key}`, 'ResourceBundle', key);
        }
        return this.entries.get(key);
    }

    // java.util.ResourceBundle.getString(Ljava/lang/String;)Ljava/lang/String;
    getString(key: string | null): string {
        return String(this.getObject(key));
    }
}

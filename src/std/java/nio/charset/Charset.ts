// Copied by rs-lazarus from its std/src/java/nio/charset/Charset.ts into the RuneScape 2 (rev 668)
// client (built 2011-10-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { requireNonNull } from '../../../jvm';

const CANONICAL: Record<string, string> = {
    'iso-8859-1': 'ISO-8859-1',
    'iso8859_1': 'ISO-8859-1',
    'latin1': 'ISO-8859-1',
    'us-ascii': 'US-ASCII',
    'ascii': 'US-ASCII',
    'utf-8': 'UTF-8',
    'utf8': 'UTF-8',
    'windows-1252': 'windows-1252',
    'cp1252': 'windows-1252',
};

// java.nio.charset.Charset
export class Charset {
    private readonly canonicalName: string;

    // Constructs a java.nio.charset.Charset from its canonical name.
    private constructor(canonicalName: string) {
        this.canonicalName = canonicalName;
    }

    // java.nio.charset.Charset.forName(Ljava/lang/String;)Ljava/nio/charset/Charset;
    static forName(charsetName: string | null): Charset {
        const label = requireNonNull(charsetName);
        const canonical = CANONICAL[label.toLowerCase()];
        if (canonical === undefined) {
            throw new RangeError('UnsupportedCharsetException: ' + label);
        }
        return new Charset(canonical);
    }

    // java.nio.charset.Charset.name()Ljava/lang/String;
    name(): string {
        return this.canonicalName;
    }

    // java.nio.charset.Charset.toString()Ljava/lang/String;
    toString(): string {
        return this.canonicalName;
    }
}

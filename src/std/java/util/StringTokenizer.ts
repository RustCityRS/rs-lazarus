// Copied by rs-lazarus from its std/src/java/util/StringTokenizer.ts into the Old School RuneScape
// (rev 225) client (built 2024-09-02), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { NoSuchElementException } from './NoSuchElementException';
import { NullPointerException } from '../lang/NullPointerException';

// java.util.StringTokenizer
export class StringTokenizer {
    private index = 0;
    private readonly source: string;
    private readonly delimiters: Set<string> | null;

    // java.util.StringTokenizer.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(text: string | null, delimiters: string | null = ' \t\n\r\f') {
        if (text === null) {
            throw new NullPointerException();
        }
        this.source = text;
        this.delimiters = delimiters === null ? null : new Set(delimiters);
    }

    // java.util.StringTokenizer.hasMoreTokens()Z
    hasMoreTokens(): boolean {
        return this.scan(this.index, true) < this.source.length;
    }

    // java.util.StringTokenizer.nextToken()Ljava/lang/String;
    nextToken(): string {
        const start = this.scan(this.index, true);
        if (start === this.source.length) {
            throw new NoSuchElementException();
        }
        this.index = this.scan(start, false);
        return this.source.slice(start, this.index);
    }

    // Locates token boundaries for java.util.StringTokenizer.
    private scan(index: number, skip: boolean): number {
        if (this.delimiters === null) {
            throw new NullPointerException();
        }
        while (index < this.source.length) {
            const ch = String.fromCodePoint(this.source.codePointAt(index)!);
            if (this.delimiters.has(ch) !== skip) {
                break;
            }
            index += ch.length;
        }
        return index;
    }
}

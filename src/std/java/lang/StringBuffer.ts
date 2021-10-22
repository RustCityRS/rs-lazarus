// Copied by rs-lazarus from its std/src/java/lang/StringBuffer.ts into the Old School RuneScape
// (rev 201) client (built 2021-10-22), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { requireNonNull, StringOps } from '../../jvm';

// java.lang.StringBuffer
export class StringBuffer {
    private buf: string;

    // java.lang.StringBuffer.<init>(Ljava/lang/String;)V
    // java.lang.StringBuffer.<init>(I)V
    constructor(initial?: string | number | null) {
        this.buf = typeof initial === 'string' ? initial : '';
    }

    // java.lang.StringBuffer.insert(IC)Ljava/lang/StringBuffer;
    // java.lang.StringBuffer.insert(ILjava/lang/String;)Ljava/lang/StringBuffer;
    insert(index: number, value: string | number | null): this {
        if (index < 0 || index > this.buf.length) {
            throw new RangeError('StringIndexOutOfBoundsException');
        }
        this.buf = this.buf.slice(0, index) + (typeof value === 'number' ? String.fromCharCode(value) : String(value)) + this.buf.slice(index);
        return this;
    }

    // java.lang.StringBuffer.indexOf(Ljava/lang/String;)I
    indexOf(text: string | null): number {
        return this.buf.indexOf(requireNonNull(text));
    }

    // java.lang.StringBuffer.substring(I)Ljava/lang/String;
    // java.lang.StringBuffer.substring(II)Ljava/lang/String;
    substring(start: number, end = this.buf.length): string {
        return StringOps.substringRange(this.buf, start, end);
    }

    // java.lang.StringBuffer.deleteCharAt(I)Ljava/lang/StringBuilder;
    deleteCharAt(index: number): this {
        this.charAt(index);
        this.buf = this.buf.slice(0, index) + this.buf.slice(index + 1);
        return this;
    }

    // java.lang.StringBuffer.append(Ljava/lang/Object;)Ljava/lang/StringBuffer;
    append(value: unknown): this {
        if (value === null || value === undefined) {
            this.buf += 'null';
        } else {
            this.buf += String(value);
        }
        return this;
    }

    // java.lang.StringBuffer.append(C)Ljava/lang/StringBuffer;
    appendChar(ch: number): this {
        this.buf += String.fromCharCode(ch & 0xffff);
        return this;
    }

    // java.lang.StringBuffer.append([C)Ljava/lang/StringBuffer;
    appendChars(chars: Uint16Array | null): this {
        this.buf += StringOps.fromChars(chars);
        return this;
    }

    // java.lang.StringBuffer.length()I
    length(): number {
        return this.buf.length | 0;
    }

    // java.lang.StringBuffer.charAt(I)C
    charAt(index: number): number {
        if (index < 0 || index >= this.buf.length) {
            throw new RangeError('StringIndexOutOfBoundsException: index ' + index + ',length ' + this.buf.length);
        }
        return this.buf.charCodeAt(index);
    }

    // java.lang.StringBuffer.setCharAt(IC)V
    setCharAt(index: number, ch: number): void {
        if (index < 0 || index >= this.buf.length) {
            throw new RangeError('StringIndexOutOfBoundsException: index ' + index + ',length ' + this.buf.length);
        }
        this.buf = this.buf.slice(0, index) + String.fromCharCode(ch & 0xffff) + this.buf.slice(index + 1);
    }

    // java.lang.StringBuffer.setLength(I)V
    setLength(length: number): void {
        if (length < 0) {
            throw new RangeError('StringIndexOutOfBoundsException');
        }
        this.buf = length <= this.buf.length ? this.buf.slice(0, length) : this.buf.padEnd(length, '\0');
    }

    // java.lang.StringBuffer.reverse()Ljava/lang/StringBuffer;
    reverse(): this {
        // Code points, not UTF-16 units, so surrogate pairs stay in order like Java's reverse().
        this.buf = Array.from(this.buf).reverse().join('');
        return this;
    }

    // java.lang.StringBuffer.toString()Ljava/lang/String;
    toString(): string {
        return this.buf;
    }
}

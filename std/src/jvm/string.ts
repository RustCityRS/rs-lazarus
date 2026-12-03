import { requireNonNull } from './arrays';

export const StringOps = {
    empty(): string {
        return '';
    },
    fromString(s: string | null): string {
        return requireNonNull(s);
    },
    fromBytes(bytes: Int8Array | null): string {
        const b = requireNonNull(bytes);
        return StringOps.fromBytesRange(b, 0, b.length);
    },
    fromBytesRange(bytes: Int8Array | null, offset: number, length: number): string {
        const b = requireNonNull(bytes);
        let out = '';
        const end = (offset + length) | 0;
        for (let i = offset | 0; i < end; i++) {
            out += String.fromCharCode(b[i] & 0xff);
        }
        return out;
    },
    fromBytesCharset(bytes: Int8Array | null, charset: string | null): string {
        const b = requireNonNull(bytes);
        return StringOps.fromBytesRangeCharset(b, 0, b.length, charset);
    },
    fromBytesRangeCharset(
        bytes: Int8Array | null,
        offset: number,
        length: number,
        charset: string | null,
    ): string {
        const b = requireNonNull(bytes);
        const start = offset | 0;
        const len = length | 0;
        const label = (charset ?? 'ISO-8859-1').toLowerCase();
        if (label === 'utf-8' || label === 'utf8') {
            const view = new Uint8Array(b.buffer, b.byteOffset + start, Math.max(0, len));
            return new TextDecoder('utf-8').decode(view);
        }
        return StringOps.fromBytesRange(b, start, len);
    },
    fromChars(chars: Uint16Array | null): string {
        const c = requireNonNull(chars);
        return StringOps.fromCharsRange(c, 0, c.length);
    },
    fromCharsRange(chars: Uint16Array | null, offset: number, length: number): string {
        const c = requireNonNull(chars);
        let out = '';
        const end = (offset + length) | 0;
        for (let i = offset | 0; i < end; i++) {
            out += String.fromCharCode(c[i]);
        }
        return out;
    },
    fromAny(v: unknown): string {
        return v === null || v === undefined ? 'null' : String(v);
    },

    length(s: string | null): number {
        return requireNonNull(s).length | 0;
    },
    charAt(s: string | null, index: number): number {
        const str = requireNonNull(s);
        index |= 0;
        if (index < 0 || index >= str.length) {
            throw new RangeError('StringIndexOutOfBoundsException: ' + index);
        }
        return str.charCodeAt(index);
    },
    equals(s: string | null, other: unknown): boolean {
        return requireNonNull(s) === other;
    },
    equalsIgnoreCase(s: string | null, other: string | null): boolean {
        const str = requireNonNull(s);
        return other !== null && str.toLowerCase() === other.toLowerCase();
    },
    startsWith(s: string | null, prefix: string | null): boolean {
        return requireNonNull(s).startsWith(requireNonNull(prefix));
    },
    endsWith(s: string | null, suffix: string | null): boolean {
        return requireNonNull(s).endsWith(requireNonNull(suffix));
    },
    indexOfChar(s: string | null, ch: number): number {
        return requireNonNull(s).indexOf(String.fromCharCode(ch & 0xffff)) | 0;
    },
    indexOf(s: string | null, chOrSub: number | string | null, fromIndex = 0): number {
        const needle =
            typeof chOrSub === 'number' ? String.fromCharCode(chOrSub & 0xffff) : requireNonNull(chOrSub);
        return requireNonNull(s).indexOf(needle, Math.max(0, fromIndex | 0)) | 0;
    },
    indexOfStr(s: string | null, sub: string | null): number {
        return requireNonNull(s).indexOf(requireNonNull(sub)) | 0;
    },
    indexOfStrFrom(s: string | null, sub: string | null, fromIndex: number): number {
        return requireNonNull(s).indexOf(requireNonNull(sub), Math.max(0, fromIndex | 0)) | 0;
    },
    lastIndexOfStr(s: string | null, sub: string | null): number {
        return requireNonNull(s).lastIndexOf(requireNonNull(sub)) | 0;
    },
    lastIndexOfChar(s: string | null, ch: number): number {
        return requireNonNull(s).lastIndexOf(String.fromCharCode(ch & 0xffff)) | 0;
    },
    substringFrom(s: string | null, beginIndex: number): string {
        return requireNonNull(s).substring(beginIndex | 0);
    },
    substringRange(s: string | null, beginIndex: number, endIndex: number): string {
        return requireNonNull(s).substring(beginIndex | 0, endIndex | 0);
    },
    replace(s: string | null, oldChar: number, newChar: number): string {
        return requireNonNull(s).replaceAll(
            String.fromCharCode(oldChar & 0xffff),
            String.fromCharCode(newChar & 0xffff),
        );
    },
    // java.lang.String.toLowerCase()Ljava/lang/String;
    // java.lang.String.toLowerCase(Ljava/util/Locale;)Ljava/lang/String;
    toLowerCase(s: string | null, locale?: { tag: string } | null): string {
        const str = requireNonNull(s);
        return locale === undefined ? str.toLowerCase() : str.toLocaleLowerCase(requireNonNull(locale).tag || undefined);
    },
    toUpperCase(s: string | null): string {
        return requireNonNull(s).toUpperCase();
    },
    trim(s: string | null): string {
        const str = requireNonNull(s);
        let start = 0;
        let end = str.length;
        while (start < end && str.charCodeAt(start) <= 0x20) start++;
        while (end > start && str.charCodeAt(end - 1) <= 0x20) end--;
        return str.substring(start, end);
    },
    toCharArray(s: string | null): Uint16Array {
        const str = requireNonNull(s);
        const out = new Uint16Array(str.length);
        for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i);
        return out;
    },
    getBytesAll(s: string | null): Int8Array {
        const str = requireNonNull(s);
        const out = new Int8Array(str.length);
        for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i) & 0xff;
        return out;
    },
    getBytesCharset(s: string | null, charset: string | null): Int8Array {
        const str = requireNonNull(s);
        const label = (charset ?? 'ISO-8859-1').toLowerCase();
        if (label === 'utf-8' || label === 'utf8') {
            const encoded = new TextEncoder().encode(str);
            return new Int8Array(encoded.buffer, encoded.byteOffset, encoded.byteLength);
        }
        return StringOps.getBytesAll(str);
    },
    // java.lang.String.getBytes(Ljava/nio/charset/Charset;)[B
    getBytes(s: string | null, charset: { name(): string } | null): Int8Array {
        return StringOps.getBytesCharset(s, requireNonNull(charset).name());
    },
    // java.lang.String.intern()Ljava/lang/String;
    intern(s: string | null): string {
        // JS strings compare by value, so every string is already canonical.
        return requireNonNull(s);
    },
    // java.lang.String.toString()Ljava/lang/String;
    toString(s: string | null): string {
        return requireNonNull(s);
    },
    // java.lang.String.compareTo(Ljava/lang/String;)I
    compareTo(s: string | null, other: string | null): number {
        const a = requireNonNull(s);
        const b = requireNonNull(other);
        const n = Math.min(a.length, b.length);
        for (let i = 0; i < n; i++) {
            const d = a.charCodeAt(i) - b.charCodeAt(i);
            if (d !== 0) return d;
        }
        return a.length - b.length;
    },
    getBytesRange(
        s: string | null,
        srcBegin: number,
        srcEnd: number,
        dst: Int8Array | null,
        dstBegin: number,
    ): void {
        const str = requireNonNull(s);
        const out = requireNonNull(dst);
        let d = dstBegin | 0;
        for (let i = srcBegin | 0; i < (srcEnd | 0); i++) {
            out[d++] = str.charCodeAt(i) & 0xff;
        }
    },
    valueOfInt(v: number): string {
        return String(v | 0);
    },
    valueOfLong(v: bigint): string {
        return v.toString();
    },
    valueOfBool(v: boolean): string {
        return v ? 'true' : 'false';
    },
    valueOfChar(v: number): string {
        return String.fromCharCode(v & 0xffff);
    },
    valueOfObj(v: unknown): string {
        return v === null || v === undefined ? 'null' : String(v);
    },
    split(s: string | null, regex: string | null, limit = 0): Array<string | null> {
        const str = requireNonNull(s);
        const pat = requireNonNull(regex);
        const re = new RegExp(pat);
        const parts = str.split(re);
        if (limit === 0) {
            while (parts.length > 0 && parts[parts.length - 1] === '') {
                parts.pop();
            }
        }
        return parts;
    },
};

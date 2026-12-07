import { StringIndexOutOfBoundsException } from '../java/lang/StringIndexOutOfBoundsException';
import { requireNonNull } from './arrays';
import { foldChar } from './character';

// Limit the number of arguments passed to String.fromCharCode in a single call.
const CHAR_CHUNK_SIZE = 8192;

// java.lang.String
export const StringOps = {
    // java.lang.String.concat(Ljava/lang/String;)Ljava/lang/String;
    concat(text: string | null, suffix: string | null): string {
        return requireNonNull(text) + requireNonNull(suffix);
    },
    // java.lang.String.hashCode()I
    hashCode(text: string | null): number {
        const value = requireNonNull(text);
        let hash = 0;
        for (let i = 0; i < value.length; i++) {
            hash = (Math.imul(hash, 31) + value.charCodeAt(i)) | 0;
        }
        return hash;
    },
    // java.lang.String.isEmpty()Z
    isEmpty(text: string | null): boolean {
        return requireNonNull(text).length === 0;
},
    // java.lang.String.getChars(II[CI)V
    getChars(text: string | null, start: number, end: number, dest: Uint16Array | null, offset: number): void {
        const source = requireNonNull(text);
        if (start < 0 || end > source.length || start > end) {
            throw new StringIndexOutOfBoundsException();
}
        const array = requireNonNull(dest);
        if (offset < 0 || end - start > array.length - offset) {
            throw new RangeError('ArrayIndexOutOfBoundsException');
}
        for (let i = start; i < end; i++) {
            array[offset++] = source.charCodeAt(i);
}
    },
    // java.lang.String.format(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;
    format(pattern: string | null, args: unknown[] | null): string {
        let next = 0;
        return requireNonNull(pattern).replace(/%(?:(\d+)\$)?([%nsd])/g, (_, position: string | undefined, conversion: string) => {
            if (conversion === '%') {
                return '%';
}
            if (conversion === 'n') {
                return '\n';
}
            const index = position === undefined ? next++ : Number(position) - 1;
            if (args !== null && index >= args.length) {
                throw new RangeError('MissingFormatArgumentException');
}
            return String(args?.[index] ?? null);
        });
    },
    // java.lang.String.replaceAll(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;
    replaceAll(text: string | null, pattern: string | null, replacement: string | null): string {
        const source = requireNonNull(text), regex = new RegExp(requireNonNull(pattern), 'g'), sub = requireNonNull(replacement);
        if (!/[\\$]/.test(sub)) {
            return source.replace(regex, () => sub);
}
        return source.replace(regex, (...match) => sub.replace(/\\(.)|\$(\d+)/g, (_, escaped, group) => {
            if (escaped !== undefined) {
                return escaped;
}
            if (Number(group) >= match.length - 2) {
                throw new RangeError('No such group');
}
            return match[Number(group)] ?? '';
        }));
    },
    // java.lang.String.<init>()V
    empty(): string {
        return '';
    },
    // java.lang.String.<init>(Ljava/lang/String;)V
    fromString(s: string | null): string {
        return requireNonNull(s);
    },
    // java.lang.String.<init>([B)V
    fromBytes(bytes: Int8Array | null): string {
        const b = requireNonNull(bytes);
        return StringOps.fromBytesRange(b, 0, b.length);
    },
    // java.lang.String.<init>([BII)V
    fromBytesRange(bytes: Int8Array | null, offset: number, length: number): string {
        const b = requireNonNull(bytes);
        let out = '';
        const end = (offset + length) | 0;
        for (let i = offset | 0; i < end; i++) {
            out += String.fromCharCode(b[i] & 0xff);
        }
        return out;
    },
    // java.lang.String.<init>([BLjava/lang/String;)V
    fromBytesCharset(bytes: Int8Array | null, charset: string | null): string {
        const b = requireNonNull(bytes);
        return StringOps.fromBytesRangeCharset(b, 0, b.length, charset);
    },
    // java.lang.String.<init>([BIILjava/lang/String;)V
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
    // java.lang.String.<init>([C)V and java.lang.String.valueOf([C)Ljava/lang/String;
    fromChars(chars: Uint16Array | null): string {
        const c = requireNonNull(chars);
        return StringOps.fromCharsRange(c, 0, c.length);
    },
    // java.lang.String.<init>([CII)V
    fromCharsRange(chars: Uint16Array | null, offset: number, length: number): string {
        offset |= 0;
        length |= 0;
        if (offset < 0) throw new StringIndexOutOfBoundsException(offset);
        if (length < 0) throw new StringIndexOutOfBoundsException(length);
        const c = requireNonNull(chars);
        if (offset > c.length - length) throw new StringIndexOutOfBoundsException((offset + length) | 0);
        if (length === 0) return '';
        if (offset === 0 && length === c.length && length <= CHAR_CHUNK_SIZE) {
            return Reflect.apply(String.fromCharCode, undefined, c);
        }
        const end = offset + length;
        let out = '';
        for (let i = offset; i < end; i += CHAR_CHUNK_SIZE) {
            out += Reflect.apply(String.fromCharCode, undefined, c.subarray(i, Math.min(i + CHAR_CHUNK_SIZE, end)));
        }
        return out;
    },
    // Fallback for java.lang.String.<init> overloads lowered by Lazarus.
    fromAny(v: unknown): string {
        return v === null || v === undefined ? 'null' : String(v);
    },

    // java.lang.String.length()I
    length(s: string | null): number {
        return requireNonNull(s).length | 0;
    },
    // java.lang.String.charAt(I)C
    charAt(s: string | null, index: number): number {
        const str = requireNonNull(s);
        index |= 0;
        if (index < 0 || index >= str.length) {
            throw new RangeError('StringIndexOutOfBoundsException: ' + index);
        }
        return str.charCodeAt(index);
    },
    // java.lang.String.equals(Ljava/lang/Object;)Z
    equals(s: string | null, other: unknown): boolean {
        return requireNonNull(s) === other;
    },
    // java.lang.String.equalsIgnoreCase(Ljava/lang/String;)Z
    equalsIgnoreCase(s: string | null, other: string | null): boolean {
        const str = requireNonNull(s);
        if (other === null || str.length !== other.length) return false;
        if (str === other) return true;
        for (let i = 0; i < str.length; i++) {
            const left = str.charCodeAt(i);
            const right = other.charCodeAt(i);
            if (left !== right && foldChar(left) !== foldChar(right)) return false;
        }
        return true;
    },
    // java.lang.String.contains(Ljava/lang/CharSequence;)Z
    contains(s: string | null, seq: { toString(): string } | null): boolean {
        return requireNonNull(s).includes(requireNonNull(seq).toString());
    },
    // java.lang.String.startsWith(Ljava/lang/String;)Z
    startsWith(s: string | null, prefix: string | null): boolean {
        return requireNonNull(s).startsWith(requireNonNull(prefix));
    },
    // java.lang.String.regionMatches(ILjava/lang/String;II)Z
    // java.lang.String.regionMatches(ZILjava/lang/String;II)Z
    regionMatches(s: string | null, ...args: [number, string | null, number, number] | [boolean, number, string | null, number, number]): boolean {
        const text = requireNonNull(s);
        const ignoreCase = args.length === 5 ? args[0] : false;
        const [offset, other, otherOffset, length] = (args.length === 5 ? args.slice(1) : args) as [number, string | null, number, number];
        const otherText = requireNonNull(other);
        if (otherOffset < 0 || offset < 0 || offset > text.length - length || otherOffset > otherText.length - length) {
            return false;
        }
        for (let i = 0; i < length; i++) {
            let a = text.charCodeAt(offset + i);
            let b = otherText.charCodeAt(otherOffset + i);
            if (a === b) continue;
            if (!ignoreCase) return false;
            a = String.fromCharCode(a).toUpperCase().charCodeAt(0);
            b = String.fromCharCode(b).toUpperCase().charCodeAt(0);
            if (a === b) continue;
            if (String.fromCharCode(a).toLowerCase() !== String.fromCharCode(b).toLowerCase()) return false;
        }
        return true;
    },
    // java.lang.String.endsWith(Ljava/lang/String;)Z
    endsWith(s: string | null, suffix: string | null): boolean {
        return requireNonNull(s).endsWith(requireNonNull(suffix));
    },
    // java.lang.String.indexOf(I)I
    indexOfChar(s: string | null, ch: number): number {
        return requireNonNull(s).indexOf(String.fromCharCode(ch & 0xffff)) | 0;
    },
    // java.lang.String.indexOf(II)I
    // java.lang.String.indexOf(Ljava/lang/String;I)I
    indexOf(s: string | null, chOrSub: number | string | null, fromIndex = 0): number {
        const needle =
            typeof chOrSub === 'number' ? String.fromCharCode(chOrSub & 0xffff) : requireNonNull(chOrSub);
        return requireNonNull(s).indexOf(needle, Math.max(0, fromIndex | 0)) | 0;
    },
    // java.lang.String.indexOf(Ljava/lang/String;)I
    indexOfStr(s: string | null, sub: string | null): number {
        return requireNonNull(s).indexOf(requireNonNull(sub)) | 0;
    },
    // java.lang.String.indexOf(Ljava/lang/String;I)I
    indexOfStrFrom(s: string | null, sub: string | null, fromIndex: number): number {
        return requireNonNull(s).indexOf(requireNonNull(sub), Math.max(0, fromIndex | 0)) | 0;
    },
    // java.lang.String.lastIndexOf(Ljava/lang/String;)I
    lastIndexOfStr(s: string | null, sub: string | null): number {
        return requireNonNull(s).lastIndexOf(requireNonNull(sub)) | 0;
    },
    // java.lang.String.lastIndexOf(I)I
    lastIndexOfChar(s: string | null, ch: number): number {
        return requireNonNull(s).lastIndexOf(String.fromCharCode(ch & 0xffff)) | 0;
    },
    // java.lang.String.substring(I)Ljava/lang/String;
    substringFrom(s: string | null, beginIndex: number): string {
        return requireNonNull(s).substring(beginIndex | 0);
    },
    // java.lang.String.substring(II)Ljava/lang/String;
    substringRange(s: string | null, beginIndex: number, endIndex: number): string {
        return requireNonNull(s).substring(beginIndex | 0, endIndex | 0);
    },
    // java.lang.String.replace(CC)Ljava/lang/String;
    // java.lang.String.replace(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;
    replace(s: string | null, oldChar: number | { toString(): string } | null, newChar: number | { toString(): string } | null): string {
        if (typeof oldChar !== 'number' || typeof newChar !== 'number') {
            return requireNonNull(s).replaceAll(requireNonNull(oldChar).toString(), () => requireNonNull(newChar).toString());
}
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
    // java.lang.String.toUpperCase()Ljava/lang/String;
    toUpperCase(s: string | null): string {
        return requireNonNull(s).toUpperCase();
    },
    // java.lang.String.trim()Ljava/lang/String;
    trim(s: string | null): string {
        const str = requireNonNull(s);
        let start = 0;
        let end = str.length;
        while (start < end && str.charCodeAt(start) <= 0x20) start++;
        while (end > start && str.charCodeAt(end - 1) <= 0x20) end--;
        return str.substring(start, end);
    },
    // java.lang.String.toCharArray()[C
    toCharArray(s: string | null): Uint16Array {
        const str = requireNonNull(s);
        const out = new Uint16Array(str.length);
        for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i);
        return out;
    },
    // java.lang.String.getBytes()[B
    getBytesAll(s: string | null): Int8Array {
        const str = requireNonNull(s);
        const out = new Int8Array(str.length);
        for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i) & 0xff;
        return out;
    },
    // java.lang.String.getBytes(Ljava/lang/String;)[B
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
    // java.lang.String.getBytes(II[BI)V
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
    // java.lang.String.valueOf(I)Ljava/lang/String;
    valueOfInt(v: number): string {
        return String(v | 0);
    },
    // java.lang.String.valueOf(J)Ljava/lang/String;
    valueOfLong(v: bigint): string {
        return v.toString();
    },
    // java.lang.String.valueOf(Z)Ljava/lang/String;
    valueOfBool(v: boolean): string {
        return v ? 'true' : 'false';
    },
    // java.lang.String.valueOf(C)Ljava/lang/String;
    valueOfChar(v: number): string {
        return String.fromCharCode(v & 0xffff);
    },
    // java.lang.String.valueOf(Ljava/lang/Object;)Ljava/lang/String;
    valueOfObj(v: unknown): string {
        return v === null || v === undefined ? 'null' : String(v);
    },
    // java.lang.String.split(Ljava/lang/String;I)[Ljava/lang/String;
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

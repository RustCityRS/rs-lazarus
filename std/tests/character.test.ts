import { describe, expect, test } from 'bun:test';
import { createHash } from 'node:crypto';
import { Character } from '../src/java/lang/Character';
import { NullPointerException } from '../src/java/lang/NullPointerException';
import { StringBuffer } from '../src/java/lang/StringBuffer';
import { StringIndexOutOfBoundsException } from '../src/java/lang/StringIndexOutOfBoundsException';
import { StringOps } from '../src/jvm/string';

const code = (s: string) => s.charCodeAt(0);

describe('java.lang.Character', () => {
    test('uses Java 8 uppercase properties and single-char case mappings', () => {
        expect(Character.isUpperCase(code('7'))).toBe(false);
        expect(Character.isUpperCase(code('Ⅰ'))).toBe(true);
        expect(Character.isUpperCase(0x10041)).toBe(true);
        expect(Character.toLowerCase(code('İ'))).toBe(code('i'));
        expect(Character.toUpperCase(0x1f80)).toBe(0x1f88);
        expect(Character.isSpaceChar(0x180e)).toBe(true);
        expect(Character.isLetter(0x1c90)).toBe(false);
    });

    test('matches the Java 8 Character API for every UTF-16 code unit', () => {
        const bytes = new Uint8Array(0x10000 * 7);
        const view = new DataView(bytes.buffer);
        for (let c = 0; c <= 0xffff; c++) {
            const i = c * 7;
            bytes[i] = Number(Character.isUpperCase(c)) | (Number(Character.isTitleCase(c)) << 1)
                | (Number(Character.isLetter(c)) << 2) | (Number(Character.isLetterOrDigit(c)) << 3)
                | (Number(Character.isSpaceChar(c)) << 4) | (Number(Character.isISOControl(c)) << 5);
            view.setUint16(i + 1, Character.toUpperCase(c));
            view.setUint16(i + 3, Character.toLowerCase(c));
            view.setUint16(i + 5, Character.toTitleCase(c));
        }
        // SHA-256 of these flags and big-endian char results obtained directly from OpenJDK 8u452.
        expect(createHash('sha256').update(bytes).digest('hex')).toBe('ad8cbf5816bdcd3a7da1f8be01e7fcee32796ebe6d25f30c393060b4f69805cc');
    });

    test('isLetter', () => {
        expect(Character.isLetter(code('a'))).toBe(true);
        expect(Character.isLetter(code('Z'))).toBe(true);
        expect(Character.isLetter(code('é'))).toBe(true);
        expect(Character.isLetter(code('7'))).toBe(false);
        expect(Character.isLetter(code(' '))).toBe(false);
        expect(Character.isLetter(code('_'))).toBe(false);
    });

    test('isSpaceChar: separators only, not every whitespace', () => {
        expect(Character.isSpaceChar(code(' '))).toBe(true);
        expect(Character.isSpaceChar(0xa0)).toBe(true); // no-break space
        expect(Character.isSpaceChar(0x2028)).toBe(true); // line separator
        expect(Character.isSpaceChar(0x2029)).toBe(true); // paragraph separator
        expect(Character.isSpaceChar(code('\t'))).toBe(false);
        expect(Character.isSpaceChar(code('\n'))).toBe(false);
        expect(Character.isSpaceChar(code('a'))).toBe(false);
    });

    test('toTitleCase', () => {
        expect(Character.toTitleCase(code('a'))).toBe(code('A'));
        expect(Character.toTitleCase(code('A'))).toBe(code('A'));
        expect(Character.toTitleCase(code('1'))).toBe(code('1'));
        expect(Character.toTitleCase(code('ß'))).toBe(code('ß')); // no single-char upper case
        expect(Character.toTitleCase(0x01c4)).toBe(0x01c5); // DŽ -> Dž
        expect(Character.toTitleCase(0x01c6)).toBe(0x01c5); // dž -> Dž
        expect(Character.toTitleCase(0x01c9)).toBe(0x01c8); // lj -> Lj
        expect(Character.toTitleCase(0x01cc)).toBe(0x01cb); // nj -> Nj
        expect(Character.toTitleCase(0x01f3)).toBe(0x01f2); // dz -> Dz
    });
});

describe('java.lang.String UTF-16 operations', () => {
    test('equalsIgnoreCase uses Java 8 simple case mappings for each char', () => {
        for (const [a, b] of [['displayfps', 'DISPLAYFPS'], ['ς', 'σ'], ['İ', 'ı'], ['K', 'k'], ['ß', 'ẞ']]) {
            expect(StringOps.equalsIgnoreCase(a, b)).toBe(true);
        }
        for (const [a, b] of [['İ', 'i\u0307'], ['ß', 'ss'], ['\ud801\udc00', '\ud801\udc28'], ['a-b', 'a_b']]) {
            expect(StringOps.equalsIgnoreCase(a, b)).toBe(false);
        }
        expect(StringOps.equalsIgnoreCase('', '')).toBe(true);
        expect(StringOps.equalsIgnoreCase('', null)).toBe(false);
        expect(() => StringOps.equalsIgnoreCase(null, null)).toThrow(NullPointerException);
    });

    test('constructors and append(char[]) copy the requested code units including isolated surrogates', () => {
        const chars = new Uint16Array(20000).fill(code('a'));
        chars[0] = 0xfeff;
        chars[1] = 0xdc00;
        chars[8192] = 0xd800;
        chars[8193] = 0xdc00;
        chars[19999] = 0xd800;
        const expected = '\ufeff\udc00' + 'a'.repeat(8190) + '\ud800\udc00' + 'a'.repeat(11805) + '\ud800';
        expect(StringOps.fromChars(chars)).toBe(expected);
        expect(StringOps.fromCharsRange(chars, 1, 19998)).toBe(expected.slice(1, -1));
        expect(StringOps.fromCharsRange(chars, chars.length, 0)).toBe('');
        const buffer = new StringBuffer('#').appendChars(chars);
        chars.fill(0);
        expect(buffer.toString()).toBe('#' + expected);
    });

    test('invalid string slices throw in Java constructor order', () => {
        const chars = Uint16Array.of(65, 66);
        for (const [offset, length] of [[-1, 0], [0, -1], [2, 1], [3, 0], [0x7fffffff, 1]]) {
            expect(() => StringOps.fromCharsRange(chars, offset, length)).toThrow(StringIndexOutOfBoundsException);
        }
        expect(() => StringOps.fromCharsRange(null, -1, 0)).toThrow(StringIndexOutOfBoundsException);
        expect(() => StringOps.fromCharsRange(null, 0, -1)).toThrow(StringIndexOutOfBoundsException);
        expect(() => StringOps.fromCharsRange(null, 0, 0)).toThrow(NullPointerException);
    });
});

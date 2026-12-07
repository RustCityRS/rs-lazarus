import { checkCast, markInterfaces, requireNonNull } from '../../jvm';
import type { Comparable } from './Comparable';
import { CharFlag, charFlags, lowerChar, titleChar, upperChar } from '../../jvm/character';
import { Class } from './Class';

// First character in each non-ASCII BMP decimal digit range of Java 8 CharacterData.
const DECIMAL_ZEROS = [
    0x0660, 0x06f0, 0x07c0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6, 0x0d66,
    0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50,
    0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xaa50, 0xabf0, 0xff10,
];

// java.lang.Character
export class Character implements Comparable<Character> {
    // java.lang.Character.MIN_VALUE:C
    static readonly MIN_VALUE: number = 0x0000;
    // java.lang.Character.MAX_VALUE:C
    static readonly MAX_VALUE: number = 0xffff;
    // java.lang.Character.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.literal('char');
    // java.lang.Character.value:C
    private readonly value: number;

    // java.lang.Character.<init>(C)V
    constructor(value: number = 0) {
        this.value = value & 0xffff;
    }

    // java.lang.Character.toString(C)Ljava/lang/String;
    static toString(ch: number): string {
        return String.fromCharCode(ch);
    }

    // java.lang.Character.compareTo(Ljava/lang/Character;)I
    // java.lang.Character.compareTo(Ljava/lang/Object;)I
    compareTo(other: Character | null): number {
        const value = requireNonNull(checkCast(other, Character)).value;
        return this.value - value;
    }

    // java.lang.Character.charValue()C
    charValue(): number {
        return this.value;
    }

    // java.lang.Character.toUpperCase(C)C
    static toUpperCase(ch: number): number {
        return upperChar(ch);
    }

    // java.lang.Character.toLowerCase(C)C
    static toLowerCase(ch: number): number {
        return lowerChar(ch);
    }

    // java.lang.Character.digit(CI)I
    static digit(codeUnit: number, radix: number): number {
        if (radix < 2 || radix > 36) {
            return -1;
        }
        const ch = codeUnit & 0xffff;
        let digit = ch - 48;
        if (digit < 0 || digit > 9) {
            const lower = ch | 32;
            if (lower >= 97 && lower <= 122) {
                digit = lower - 87;
            } else if (ch >= 0xff21 && ch <= 0xff3a) {
                digit = ch - 0xff21 + 10;
            } else if (ch >= 0xff41 && ch <= 0xff5a) {
                digit = ch - 0xff41 + 10;
            } else {
                let low = 0;
                let high = DECIMAL_ZEROS.length;
                while (low < high) {
                    const mid = (low + high) >>> 1;
                    if (DECIMAL_ZEROS[mid] <= ch) {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                digit = low === 0 ? -1 : ch - DECIMAL_ZEROS[low - 1];
                if (digit > 9) {
                    return -1;
                }
            }
        }
        return digit < radix ? digit : -1;
    }

    // java.lang.Character.forDigit(II)C: '\0' when the digit or radix is out of range
    static forDigit(digit: number, radix: number): number {
        if (digit >= radix || digit < 0 || radix < 2 || radix > 36) {
            return 0;
        }
        return digit < 10 ? 48 + digit : 87 + digit;
    }

    // java.lang.Character.isLowerCase(C)Z: a letter, not upper or title case, with an upper
    // case form (the JS one too, for ß), plus the ordinal indicators.
    static isLowerCase(ch: number): boolean {
        const c = ch & 0xffff;
        if (c === 0xaa || c === 0xba) {
            return true;
        }
        const f = charFlags(c);
        if ((f & CharFlag.Letter) === 0 || (f & (CharFlag.Upper | CharFlag.Title)) !== 0) {
            return false;
        }
        const s = String.fromCharCode(c);
        return upperChar(c) !== c || s.toUpperCase() !== s;
    }

    // java.lang.Character.isUpperCase(C)Z
    static isUpperCase(ch: number): boolean {
        return (charFlags(ch) & CharFlag.Upper) !== 0;
    }

    // java.lang.Character.isTitleCase(C)Z
    static isTitleCase(ch: number): boolean {
        return (charFlags(ch) & CharFlag.Title) !== 0;
    }

    // java.lang.Character.toTitleCase(C)C
    static toTitleCase(ch: number): number {
        return titleChar(ch);
    }

    // java.lang.Character.isLetter(C)Z
    static isLetter(ch: number): boolean {
        return (charFlags(ch) & CharFlag.Letter) !== 0;
    }

    // java.lang.Character.isSpaceChar(C)Z: space, line and paragraph separators
    static isSpaceChar(ch: number): boolean {
        return (charFlags(ch) & CharFlag.Space) !== 0;
    }

    // java.lang.Character.isLetterOrDigit(C)Z
    static isLetterOrDigit(ch: number): boolean {
        return (charFlags(ch) & (CharFlag.Letter | CharFlag.Digit)) !== 0;
    }

    // java.lang.Character.isISOControl(C)Z
    static isISOControl(ch: number): boolean {
        const c = ch & 0xffff;
        return c <= 0x1f || (c >= 0x7f && c <= 0x9f);
    }
}

markInterfaces(Character, 'java/lang/Comparable');
Class.describe(Character, 'java.lang.Character', {
    superName: 'java.lang.Object',
    interfaces: ['java.io.Serializable', 'java.lang.Comparable'],
});

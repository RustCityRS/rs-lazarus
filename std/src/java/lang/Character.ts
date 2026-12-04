import { CharFlag, charFlags, lowerChar, titleChar, upperChar } from '../../jvm/character';
import { Class } from './Class';

// java.lang.Character
export class Character {
    // java.lang.Character.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('char');
    // java.lang.Character.value:C
    private readonly value: number;

    // java.lang.Character.<init>(C)V
    constructor(value: number = 0) {
        this.value = value & 0xffff;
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

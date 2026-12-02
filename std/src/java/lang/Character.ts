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
        const s = String.fromCharCode(ch & 0xffff).toUpperCase();
        return s.length === 1 ? s.charCodeAt(0) : ch & 0xffff;
    }

    // java.lang.Character.toLowerCase(C)C
    static toLowerCase(ch: number): number {
        const s = String.fromCharCode(ch & 0xffff).toLowerCase();
        return s.length === 1 ? s.charCodeAt(0) : ch & 0xffff;
    }

    // java.lang.Character.isUpperCase(C)Z
    static isUpperCase(ch: number): boolean {
        return /\p{Lu}/u.test(String.fromCharCode(ch & 0xffff));
    }

    // java.lang.Character.isTitleCase(C)Z
    static isTitleCase(ch: number): boolean {
        return /\p{Lt}/u.test(String.fromCharCode(ch & 0xffff));
    }

    // java.lang.Character.isLetterOrDigit(C)Z
    static isLetterOrDigit(ch: number): boolean {
        return /[\p{L}\p{Nd}]/u.test(String.fromCharCode(ch & 0xffff));
    }

    // java.lang.Character.isISOControl(C)Z
    static isISOControl(ch: number): boolean {
        const c = ch & 0xffff;
        return c <= 0x1f || (c >= 0x7f && c <= 0x9f);
    }
}

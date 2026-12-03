import { requireNonNull } from '../../jvm';

// java.lang.StringBuffer
export class StringBuffer {
    private buf: string;

    // java.lang.StringBuffer.<init>(Ljava/lang/String;)V
    // java.lang.StringBuffer.<init>(I)V
    constructor(initial?: string | number | null) {
        this.buf = typeof initial === 'string' ? initial : '';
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
        const c = requireNonNull(chars);
        for (let i = 0; i < c.length; i++) {
            this.buf += String.fromCharCode(c[i]);
        }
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
        if (length < 0) throw new RangeError('StringIndexOutOfBoundsException');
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

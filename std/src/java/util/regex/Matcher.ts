import { IndexOutOfBoundsException } from '../../lang/IndexOutOfBoundsException';
import { IllegalStateException } from '../../lang/IllegalStateException';

// java.util.regex.Matcher
export class Matcher {
    private match: RegExpExecArray | null = null;

    // java.util.regex.Matcher.<init>(Ljava/util/regex/Pattern;Ljava/lang/CharSequence;)V
    constructor(private readonly regex: RegExp, private readonly input: string) {
    }

    // java.util.regex.Matcher.matches()Z
    matches(): boolean {
        this.match = this.regex.exec(this.input);
        return this.match !== null;
    }

    // java.util.regex.Matcher.group()Ljava/lang/String;
    // java.util.regex.Matcher.group(I)Ljava/lang/String;
    group(index = 0): string | null {
        if (!this.match) {
            throw new IllegalStateException('No match found');
        }
        if (index < 0 || index >= this.match.length) {
            throw new IndexOutOfBoundsException();
        }
        return this.match[index] ?? null;
    }
}

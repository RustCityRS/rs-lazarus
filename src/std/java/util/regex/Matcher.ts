// Copied by rs-lazarus from its std/src/java/util/regex/Matcher.ts into the Old School RuneScape
// (rev 228) client (built 2024-12-12), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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

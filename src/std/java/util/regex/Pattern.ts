// Copied by rs-lazarus from its std/src/java/util/regex/Pattern.ts into the Old School RuneScape
// (rev 218) client (built 2023-10-20), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { NullPointerException } from '../../lang/NullPointerException';
import { Matcher } from './Matcher';

// java.util.regex.Pattern
export class Pattern {
    // Compiles the host expression backing java.util.regex.Pattern.
    private constructor(private readonly regex: RegExp) {
    }

    // java.util.regex.Pattern.compile(Ljava/lang/String;)Ljava/util/regex/Pattern;
    static compile(pattern: string | null): Pattern {
        if (pattern === null) {
            throw new NullPointerException();
        }
        return new Pattern(new RegExp('^(?:' + pattern + ')$(?![\\s\\S])'));
    }

    // java.util.regex.Pattern.matcher(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;
    matcher(input: string | null): Matcher {
        if (input === null) {
            throw new NullPointerException();
        }
        return new Matcher(this.regex, input);
    }
}

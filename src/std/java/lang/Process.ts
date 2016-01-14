// Copied by rs-lazarus from its std/src/java/lang/Process.ts into the Old School RuneScape (rev
// 105) client (built 2016-01-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { InputStream } from '../io/InputStream';

// java.lang.Process
export abstract class Process {
    // java.lang.Process.getInputStream()Ljava/io/InputStream;
    abstract getInputStream(): InputStream;

    // java.lang.Process.exitValue()I
    abstract exitValue(): number;

    // java.lang.Process.waitFor()I
    abstract waitFor(): number;
}

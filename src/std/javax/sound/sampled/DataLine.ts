// Copied by rs-lazarus from its std/src/javax/sound/sampled/DataLine.ts into the Old School
// RuneScape (rev 126) client (built 2016-11-08), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { Line } from './Line';

// javax.sound.sampled.DataLine
export abstract class DataLine extends Line {
    // javax.sound.sampled.DataLine.start()V
    abstract start(): void;

    // javax.sound.sampled.DataLine.stop()V
    abstract stop(): void;

    // javax.sound.sampled.DataLine.flush()V
    abstract flush(): void;

    // javax.sound.sampled.DataLine.drain()V
    abstract drain(): void;

    // javax.sound.sampled.DataLine.available()I
    abstract available(): number;
}

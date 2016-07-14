// Copied by rs-lazarus from its std/src/javax/sound/sampled/Line_Info.ts into the Old School
// RuneScape (rev 118) client (built 2016-07-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Class } from '../../../java/lang/Class';

// javax.sound.sampled.Line$Info
export class Line_Info {
    // javax.sound.sampled.Line$Info.lineClass:Ljava/lang/Class;
    public lineClass: Class | null;

    // javax.sound.sampled.Line$Info.<init>(Ljava/lang/Class;)V
    constructor(lineClass: Class | null = null) {
        this.lineClass = lineClass;
    }

    // javax.sound.sampled.Line$Info.<init>(Ljava/lang/Class;)V
    $jdkInit(lineClass?: Class | null): void {
        if (lineClass !== undefined) {
            this.lineClass = lineClass;
        }
    }
}

// Copied by rs-lazarus from its std/src/javax/sound/sampled/DataLine_Info.ts into the Old School
// RuneScape (rev 132) client (built 2017-01-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { Class } from '../../../java/lang/Class';
import type { AudioFormat } from './AudioFormat';
import { Line_Info } from './Line_Info';

// javax.sound.sampled.DataLine$Info
export class DataLine_Info extends Line_Info {
    public format: AudioFormat | null = null;
    // javax.sound.sampled.DataLine$Info.maxBufferSize:I
    public maxBufferSize = 0;

    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;I)V
    constructor(lineClass?: Class | null, format?: AudioFormat | null, bufferSize?: number) {
        super(lineClass ?? null);
        this.format = format ?? null;
        this.maxBufferSize = (bufferSize ?? 0) | 0;
    }

    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;)V
    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;I)V
    override $jdkInit(lineClass?: Class | null, format?: AudioFormat | null, bufferSize?: number): void {
        super.$jdkInit(lineClass);
        if (format !== undefined) {
            this.format = format;
        }
        if (bufferSize !== undefined) {
            this.maxBufferSize = bufferSize | 0;
        }
    }
}
